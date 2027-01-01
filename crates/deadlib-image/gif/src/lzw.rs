//! GIF's little-endian, late-change, 12-bit LZW, implemented locally.
use crate::{Error, reserve};

#[cold]
#[inline(never)]
fn reserve_cold<T>(vec: &mut Vec<T>, extra: usize) -> Result<(), Error> {
    reserve(vec, extra)
}

#[cold]
#[inline(never)]
fn reserve_dictionary(
    dictionary: &mut Vec<u64>,
    limit: usize,
    origin: usize,
    clear: u16,
) -> Result<(), Error> {
    let bound = limit
        .saturating_sub(origin)
        .min((4096 - clear - 2) as usize);
    dictionary
        .try_reserve_exact(bound - dictionary.len())
        .map_err(|_| Error::Allocation)
}

/// Reusable incremental LZW decoder. The caller must retain the output prefix
/// unchanged until the image ends: dictionary phrases refer to that prefix.
/// Output is bounded before every expansion, including KwKwK and frozen tables.
pub struct Decoder {
    // Output offsets relative to the last CLEAR, packed with 12-bit lengths.
    // The allocation is sized from the output bound and reused across frames.
    dictionary: Vec<u64>,
    origin: usize,
    clear: u16,
    next: u16,
    mask: u16,
    // Zero after EOI. A reset restores the initial code width.
    width: u8,
    // Same layout as a dictionary entry, with zero for an empty history.
    previous: u64,
    bits: u64,
    bit_count: u8,
}
impl Default for Decoder {
    fn default() -> Self {
        Self::new()
    }
}
impl Decoder {
    pub fn new() -> Self {
        Self {
            dictionary: Vec::new(),
            origin: 0,
            clear: 4,
            next: 6,
            mask: 7,
            width: 3,
            previous: 0,
            bits: 0,
            bit_count: 0,
        }
    }
    pub fn reset(&mut self, minimum: u8) -> Result<(), Error> {
        if !(2..=8).contains(&minimum) {
            return Err(Error::Invalid("LZW minimum code size"));
        }
        self.reset_compatible(minimum)
    }
    /// Some GIF writers use a one-bit minimum for monochrome images instead
    /// of the required two. Keep the literal alphabet and control codes intact.
    pub(crate) fn reset_compatible(&mut self, minimum: u8) -> Result<(), Error> {
        if !(1..=8).contains(&minimum) {
            return Err(Error::Invalid("LZW minimum code size"));
        }
        self.clear = 1 << minimum;
        self.clear_table();
        self.previous = 0;
        self.bits = 0;
        self.bit_count = 0;
        Ok(())
    }
    fn clear_table(&mut self) {
        self.dictionary.clear();
        self.next = self.clear + 2;
        self.width = self.clear.trailing_zeros() as u8 + 1;
        self.mask = (self.clear << 1) - 1;
    }
    pub fn ended(&self) -> bool {
        self.width == 0
    }
    pub(crate) fn literal_count(&self) -> usize {
        usize::from(self.clear)
    }
    pub fn update(
        &mut self,
        input: &[u8],
        output: &mut Vec<u8>,
        limit: usize,
    ) -> Result<(), Error> {
        if let [byte] = input
            && u16::from(self.bit_count) + 8 < u16::from(self.width)
        {
            self.bits |= u64::from(*byte) << self.bit_count;
            self.bit_count += 8;
            return Ok(());
        }
        if self.ended() {
            return Ok(());
        }
        let mut bits = self.bits;
        let mut bit_count = self.bit_count;
        let mut previous = self.previous;
        let result = self.decode_pending(
            input,
            output,
            limit,
            &mut bits,
            &mut bit_count,
            &mut previous,
        );
        // Preserve the state through the last consumed code, including on error.
        self.bits = bits;
        self.bit_count = bit_count;
        self.previous = previous;
        result
    }

    #[inline(always)]
    fn decode_pending(
        &mut self,
        mut input: &[u8],
        output: &mut Vec<u8>,
        limit: usize,
        bits: &mut u64,
        bit_count: &mut u8,
        previous: &mut u64,
    ) -> Result<(), Error> {
        while !input.is_empty() {
            if let Some(&chunk) = input.first_chunk::<8>() {
                // Refill 48 bits at once (4-5 codes at 12-bit). At most 11 bits
                // remain, so 48 more fit cleanly in u64 with zero upper bits.
                *bits |= (u64::from_le_bytes(chunk) & 0x0000_FFFF_FFFF_FFFF) << *bit_count;
                *bit_count += 48;
                input = &input[6..];
            } else if let Some(&chunk) = input.first_chunk::<4>() {
                *bits |= u64::from(u32::from_le_bytes(chunk)) << *bit_count;
                *bit_count += 32;
                input = &input[4..];
            } else if let Some(&chunk) = input.first_chunk::<2>() {
                *bits |= u64::from(u16::from_le_bytes(chunk)) << *bit_count;
                *bit_count += 16;
                input = &input[2..];
            } else if let Some((&byte, rest)) = input.split_first() {
                *bits |= u64::from(byte) << *bit_count;
                *bit_count += 8;
                input = rest;
            } else {
                break;
            }
            while *bit_count >= self.width {
                let code = *bits as u16 & self.mask;
                *bits >>= self.width;
                *bit_count -= self.width;
                let start = output.len();
                let (relative, literal) = code.overflowing_sub(self.clear);
                let length = if literal {
                    // Literals need neither control-code checks nor phrase lookup.
                    if start >= limit {
                        return Err(Error::Invalid("LZW output exceeds frame size"));
                    }
                    if start == output.capacity() {
                        reserve_cold(output, 1)?;
                    }
                    output.push(code as u8);
                    1
                } else {
                    if relative < 2 {
                        if relative == 1 {
                            self.width = 0;
                            return Ok(());
                        }
                        self.clear_table();
                        *previous = 0;
                        continue;
                    }
                    let index = usize::from(relative - 2);
                    let (offset, length) = if let Some(&entry) = self.dictionary.get(index) {
                        (
                            self.origin + (entry >> 12) as usize,
                            (entry & 4095) as usize,
                        )
                    } else if code == self.next {
                        // The mask caps codes at 4095, below the full-table sentinel.
                        if *previous == 0 {
                            return Err(Error::Invalid("LZW first code is not a literal"));
                        }
                        (
                            self.origin + (*previous >> 12) as usize,
                            (*previous & 4095) as usize + 1,
                        )
                    } else {
                        return Err(Error::Invalid("undefined LZW code"));
                    };
                    if length > limit.saturating_sub(start) {
                        return Err(Error::Invalid("LZW output exceeds frame size"));
                    }
                    let available = start - offset;
                    let remaining = limit - start;
                    if length <= 16 {
                        if available >= 16 && remaining >= 16 {
                            // A constant-size 16-byte copy avoids a variable-size memmove
                            // for short and medium phrases. Both source and temporary output
                            // are initialized and within the caller's bound; drop the extra
                            // suffix before exposing the output again.
                            if output.capacity() - start < 16 {
                                reserve_cold(output, 16)?;
                            }
                            let bytes = *output[offset..].first_chunk::<16>().unwrap();
                            output.extend_from_slice(&bytes);
                            output.truncate(start + length);
                        } else if length <= 8 && available >= 8 && remaining >= 8 {
                            if output.capacity() - start < 8 {
                                reserve_cold(output, 8)?;
                            }
                            let bytes = *output[offset..].first_chunk::<8>().unwrap();
                            output.extend_from_slice(&bytes);
                            output.truncate(start + length);
                        } else {
                            let count = length.min(available);
                            if output.capacity() - start < length {
                                reserve_cold(output, length)?;
                            }
                            output.extend_from_within(offset..offset + count);
                            if count < length {
                                output.push(output[offset]);
                            }
                        }
                    } else if length <= 32 && available >= 32 && remaining >= 32 {
                        if output.capacity() - start < 32 {
                            reserve_cold(output, 32)?;
                        }
                        let bytes = *output[offset..].first_chunk::<32>().unwrap();
                        output.extend_from_slice(&bytes);
                        output.truncate(start + length);
                    } else {
                        let count = length.min(available);
                        if output.capacity() - start < length {
                            reserve_cold(output, length)?;
                        }
                        output.extend_from_within(offset..offset + count);
                        if count < length {
                            output.push(output[offset]);
                        }
                    }
                    length
                };
                // A full table cannot use the previous phrase until CLEAR.
                if self.next == 4096 {
                    continue;
                }
                if *previous != 0 {
                    if self.dictionary.len() == self.dictionary.capacity() {
                        reserve_dictionary(&mut self.dictionary, limit, self.origin, self.clear)?;
                    }
                    self.dictionary.push(*previous + 1);
                    self.next += 1;
                    // A one-bit minimum starts with next == 1 << width, so
                    // its first insertion crosses (rather than reaches) it.
                    if self.next > self.mask && self.width < 12 {
                        self.width += 1;
                        self.mask = (self.mask << 1) | 1;
                    }
                } else {
                    self.origin = start;
                }
                // Before the table freezes, even a one-bit minimum keeps
                // phrase lengths at most 4093. Relative offsets fit 24 bits
                // even when a caller's output prefix exceeds 4 GiB.
                *previous = ((start - self.origin) as u64) << 12 | length as u64;
            }
        }
        Ok(())
    }
}

const FOUR_SYMBOL_SLOTS: usize = 4096 * 4;

// Low-discrepancy 14-bit Weyl scatter table for byte symbols. Computing the
// symbol's contribution independently of `prefix` removes the multiply from
// the loop-carried hash critical path in `encode_hashed`.
const SYM_HASH: [u16; 256] = {
    let mut table = [0u16; 256];
    let mut i = 0usize;
    while i < 256 {
        table[i] = ((i as u32).wrapping_add(1).wrapping_mul(0x9e37_79b1) >> 18) as u16;
        i += 1;
    }
    table
};

const fn direct_table_slots(pixels: usize, literals: usize) -> usize {
    // At most literals² insertions emit one pixel. The other insertions
    // emit at least two, and the final phrase leaves one or more pixels.
    let pairs = pixels - 1;
    let insertions = (pairs + literals * literals) / 2;
    let insertions = if insertions > pairs {
        pairs
    } else {
        insertions
    };
    (literals + 2 + insertions) * literals
}

pub(crate) trait BitSink {
    fn write_chunk(&mut self, bits: u64) -> Result<(), Error>;
    fn write_tail(&mut self, bits: u64, count: usize) -> Result<(), Error>;
}

pub(crate) struct DynSink<'a, F: ?Sized> {
    emit: &'a mut F,
}

impl<'a, F: FnMut(u64, usize) -> Result<(), Error> + ?Sized> DynSink<'a, F> {
    pub(crate) fn new(emit: &'a mut F) -> Self {
        Self { emit }
    }
}

impl<F: FnMut(u64, usize) -> Result<(), Error> + ?Sized> BitSink for DynSink<'_, F> {
    #[inline]
    fn write_chunk(&mut self, bits: u64) -> Result<(), Error> {
        (self.emit)(bits, 6)
    }
    #[inline]
    fn write_tail(&mut self, bits: u64, count: usize) -> Result<(), Error> {
        (self.emit)(bits, count)
    }
}

struct VecSink<'a> {
    output: &'a mut Vec<u8>,
    buf: [u8; 264],
    filled: u8,
}

impl<'a> VecSink<'a> {
    fn new(output: &'a mut Vec<u8>) -> Self {
        Self {
            output,
            buf: [0; 264],
            filled: 0,
        }
    }

    #[cold]
    #[inline(never)]
    fn flush_full(&mut self, next: usize) -> Result<(), Error> {
        reserve(self.output, 256)?;
        self.output.extend_from_slice(&self.buf[..256]);
        let tail = *self.buf[256..].first_chunk::<8>().unwrap();
        self.buf[..8].copy_from_slice(&tail);
        self.filled = (next - 256) as u8;
        Ok(())
    }

    fn finish(self) -> Result<(), Error> {
        let len = usize::from(self.filled);
        if len != 0 {
            reserve(self.output, len)?;
            self.output.extend_from_slice(&self.buf[..len]);
        }
        Ok(())
    }
}

impl BitSink for VecSink<'_> {
    #[inline(always)]
    fn write_chunk(&mut self, bits: u64) -> Result<(), Error> {
        let pos = usize::from(self.filled);
        self.buf[pos..pos + 8].copy_from_slice(&bits.to_le_bytes());
        let next = pos + 6;
        if next >= 256 {
            self.flush_full(next)
        } else {
            self.filled = next as u8;
            Ok(())
        }
    }

    #[inline(never)]
    fn write_tail(&mut self, bits: u64, count: usize) -> Result<(), Error> {
        let pos = usize::from(self.filled);
        self.buf[pos..pos + 8].copy_from_slice(&bits.to_le_bytes());
        let next = pos + count;
        if next >= 256 {
            self.flush_full(next)
        } else {
            self.filled = next as u8;
            Ok(())
        }
    }
}

/// Reusable flat-table encoder; no production codec dependencies.
pub struct Encoder(());
impl Default for Encoder {
    fn default() -> Self {
        Self::new()
    }
}
impl Encoder {
    pub fn new() -> Self {
        Self(())
    }
    pub fn encode(&mut self, input: &[u8], minimum: u8, output: &mut Vec<u8>) -> Result<(), Error> {
        let invalid = Error::Invalid("LZW minimum code size or literal range");
        let first = input.first().copied().unwrap_or(0);
        if !(2..=8).contains(&minimum) || u16::from(first) >> minimum != 0 {
            return Err(invalid);
        }
        let suffix = nonuniform_suffix(input);
        if minimum < 8
            && suffix.is_some_and(|indices| {
                indices
                    .chunks(256)
                    .any(|chunk| index_bits(chunk) >> minimum != 0)
            })
        {
            return Err(invalid);
        }
        let mut sink = VecSink::new(output);
        Self::encode_rows(
            std::iter::once(input),
            input,
            minimum,
            suffix.is_none().then_some(first),
            &mut sink,
        )?;
        sink.finish()
    }

    // The rows contain the validated indices in wire order. Phrases can span rows.
    pub(crate) fn encode_rows<'a, S: BitSink>(
        rows: impl Iterator<Item = &'a [u8]>,
        indices: &[u8],
        minimum: u8,
        repeated: Option<u8>,
        sink: &mut S,
    ) -> Result<(), Error> {
        let pixels = indices.len();
        if let Some(pixel) = repeated {
            return Self::encode_repeated(pixel, pixels, minimum, sink);
        }
        if pixels > 1024 {
            if minimum == 2 {
                if pixels <= 2048 {
                    return Self::encode_direct::<2, { direct_table_slots(2048, 4) }, _>(
                        rows, sink,
                    );
                }
                return Self::encode_direct::<2, FOUR_SYMBOL_SLOTS, _>(rows, sink);
            }
            if minimum == 3 {
                return match pixels {
                    ..=2048 => {
                        Self::encode_direct::<3, { direct_table_slots(2048, 8) }, _>(rows, sink)
                    }
                    2049..=4096 => {
                        Self::encode_direct::<3, { direct_table_slots(4096, 8) }, _>(rows, sink)
                    }
                    _ => Self::encode_direct::<3, { 4096 * 8 }, _>(rows, sink),
                };
            }
            if pixels <= 1536 && minimum != 4 {
                return Self::encode_hashed::<4096, _>(rows, minimum, sink);
            }
            if minimum == 4 {
                if pixels <= 1536 {
                    return Self::encode_direct::<4, { direct_table_slots(1536, 16) }, _>(
                        rows, sink,
                    );
                }
                if pixels <= 2048 {
                    return Self::encode_direct::<4, { direct_table_slots(2048, 16) }, _>(
                        rows, sink,
                    );
                }
                if pixels <= 3072 {
                    return Self::encode_direct::<4, { direct_table_slots(3072, 16) }, _>(
                        rows, sink,
                    );
                }
                if pixels <= 4096 {
                    return Self::encode_direct::<4, { direct_table_slots(4096, 16) }, _>(
                        rows, sink,
                    );
                }
            }
            return Self::encode_hashed::<16384, _>(rows, minimum, sink);
        }
        if pixels <= 2 {
            // CLEAR, up to two literals, and EOI all use the initial width.
            // With at most two pixels, interlacing preserves the input order.
            let clear = 1u64 << minimum;
            let width = minimum + 1;
            let (payload, used) = match *indices {
                [first, second] => (
                    (u64::from(first) << width) | (u64::from(second) << (2 * width)),
                    3 * width,
                ),
                [first] => (u64::from(first) << width, 2 * width),
                _ => (0, width),
            };
            let bits = clear | payload | ((clear + 1) << used);
            return sink.write_tail(bits, usize::from((used + width).div_ceil(8)));
        }
        if pixels == 3 {
            // The iterator preserves GIF's row order even for an interlaced column.
            let mut ordered = rows.flatten().copied();
            let first = u64::from(ordered.next().unwrap());
            let second = u64::from(ordered.next().unwrap());
            let third = u64::from(ordered.next().unwrap());
            let clear = 1u64 << minimum;
            let width = minimum + 1;
            let prefix = clear | (first << width);
            let (bits, count) = if first == second && second == third {
                // The last two literals match the first dictionary phrase.
                (
                    prefix | ((clear + 2) << (2 * width)) | ((clear + 1) << (3 * width)),
                    4 * width,
                )
            } else {
                let bits = prefix
                    | (second << (2 * width))
                    | (third << (3 * width))
                    | ((clear + 1) << (4 * width));
                // Two insertions grow the width at EOI only for a two-bit alphabet.
                (bits, 5 * width + u8::from(minimum == 2))
            };
            return sink.write_tail(bits, usize::from(count.div_ceil(8)));
        }
        if pixels == 4 {
            let mut symbols = rows.flatten().copied().map(u64::from);
            let first = symbols.next().unwrap();
            let second = symbols.next().unwrap();
            let third = symbols.next().unwrap();
            let fourth = symbols.next().unwrap();
            let clear = 1u64 << minimum;
            let width = minimum + 1;
            // For a two-bit alphabet the decoder grows after its second insertion.
            let end_width = width + u8::from(minimum == 2);
            let prefix = clear | (first << width);
            let (body, used) = if first == second && second == third {
                (
                    prefix | ((clear + 2) << (2 * width)) | (fourth << (3 * width)),
                    4 * width,
                )
            } else {
                let prefix = prefix | (second << (2 * width));
                let pair = if third == first && fourth == second {
                    clear + 2
                } else if third == second && fourth == third {
                    clear + 3
                } else {
                    0
                };
                if pair != 0 {
                    (prefix | (pair << (3 * width)), 4 * width)
                } else {
                    (
                        prefix | (third << (3 * width)) | (fourth << (4 * width)),
                        4 * width + end_width,
                    )
                }
            };
            let bits = body | ((clear + 1) << used);
            let count = used + end_width;
            if count > 48 {
                // Six nine-bit codes use the same six-byte flush and one-byte tail as BitWriter.
                sink.write_chunk(bits)?;
                return sink.write_tail(bits >> 48, 1);
            }
            return sink.write_tail(bits, usize::from(count.div_ceil(8)));
        }
        // Each insertion needs a new pixel, so the small tables stay below half full.
        if pixels <= 32 {
            return if pixels <= 8 {
                Self::encode_hashed::<16, _>(rows, minimum, sink)
            } else if minimum == 2 {
                Self::encode_direct::<2, { direct_table_slots(32, 4) }, _>(rows, sink)
            } else if minimum == 3 {
                Self::encode_direct::<3, { direct_table_slots(32, 8) }, _>(rows, sink)
            } else {
                Self::encode_hashed::<64, _>(rows, minimum, sink)
            };
        }
        match (minimum, pixels <= 256) {
            (2, true) => Self::encode_direct::<2, { direct_table_slots(256, 4) }, _>(rows, sink),
            (2, false) => Self::encode_direct::<2, { direct_table_slots(1024, 4) }, _>(rows, sink),
            (3, true) => Self::encode_direct::<3, { direct_table_slots(256, 8) }, _>(rows, sink),
            (3, false) => Self::encode_direct::<3, { direct_table_slots(1024, 8) }, _>(rows, sink),
            (_, true) => Self::encode_hashed::<512, _>(rows, minimum, sink),
            (_, false) => Self::encode_hashed::<2048, _>(rows, minimum, sink),
        }
    }

    #[inline(never)]
    fn encode_direct<'a, const MINIMUM: u8, const SLOTS: usize, S: BitSink>(
        rows: impl Iterator<Item = &'a [u8]>,
        sink: &mut S,
    ) -> Result<(), Error> {
        let mut table = [0u16; SLOTS];
        let clear = 1u16 << MINIMUM;
        let initial_width = MINIMUM + 1;
        let mut next = clear + 2;
        let mut width = initial_width;
        let mut limit = clear << 1;
        let can_clear = SLOTS >= (4096usize << MINIMUM);
        let mut bits = BitWriter {
            sink,
            bits: 0,
            count: 0,
        };
        bits.code(clear, width)?;
        let mut pending = None;
        for row in rows {
            let mut symbols = row.iter().copied();
            let Some(mut prefix) = pending.or_else(|| symbols.next().map(u16::from)) else {
                continue;
            };
            for symbol in symbols {
                let slot = (usize::from(prefix) << MINIMUM) | usize::from(symbol);
                let code = table[slot];
                if code != 0 {
                    prefix = code;
                    continue;
                }
                bits.code(prefix, width)?;
                prefix = u16::from(symbol);
                if next == limit {
                    if can_clear && limit == 4096 {
                        bits.code(clear, 12)?;
                        table.fill(0);
                        next = clear + 2;
                        width = initial_width;
                        limit = clear << 1;
                        continue;
                    }
                    width += 1;
                    limit <<= 1;
                }
                table[slot] = next;
                next += 1;
            }
            pending = Some(prefix);
        }
        if let Some(prefix) = pending {
            bits.code(prefix, width)?;
        }
        // The final prefix has caught the decoder up to the encoder's table.
        let end_width = width + u8::from(next == limit && limit < 4096);
        bits.code(clear + 1, end_width)?;
        bits.finish()
    }

    #[inline(never)]
    fn encode_hashed<'a, const SLOTS: usize, S: BitSink>(
        rows: impl Iterator<Item = &'a [u8]>,
        minimum: u8,
        sink: &mut S,
    ) -> Result<(), Error> {
        let mut table = [0u32; SLOTS];
        let mask = SLOTS - 1;
        let clear = 1u16 << minimum;
        let mut next = clear + 2;
        let initial_width = minimum + 1;
        let mut width = initial_width;
        let mut limit = clear << 1;
        let mut bits = BitWriter {
            sink,
            bits: 0,
            count: 0,
        };
        bits.code(clear, width)?;
        let mut pending = None;
        for row in rows {
            let mut symbols = row.iter().copied();
            let Some(mut prefix) = pending
                .map(|p| p & 4095)
                .or_else(|| symbols.next().map(u16::from))
            else {
                continue;
            };
            'symbols: for symbol in symbols {
                let pfx = usize::from(prefix);
                let sym = usize::from(symbol);
                let sym_h = usize::from(SYM_HASH[sym]) & mask;
                let tag = ((pfx as u32) << 20) | ((sym as u32) << 12);
                let mut slot = if SLOTS >= 8192 {
                    // `prefix < 4096` and `sym_h <= mask`, so `pfx ^ sym_h < SLOTS`
                    // with no extra mask on the `prefix` critical path.
                    pfx ^ sym_h
                } else {
                    (pfx ^ sym_h) & mask
                };
                let entry = table[slot];
                if entry != 0 {
                    let code = entry ^ tag;
                    if code < 4096 {
                        prefix = code as u16;
                        continue 'symbols;
                    }
                    let step = if SLOTS <= 4096 {
                        1
                    } else {
                        (((pfx << 3) ^ (pfx >> 5) ^ sym_h) & mask) | 1
                    };
                    loop {
                        slot = (slot + step) & mask;
                        let entry = table[slot];
                        if entry == 0 {
                            break;
                        }
                        // A matching tag leaves just the 12-bit code.
                        let code = entry ^ tag;
                        if code < 4096 {
                            prefix = code as u16;
                            continue 'symbols;
                        }
                    }
                }
                // The decoder adds this phrase after reading the next code.
                bits.code(prefix, width)?;
                prefix = u16::from(symbol);
                if next == limit {
                    if limit == 4096 {
                        bits.code(clear, 12)?;
                        table.fill(0);
                        next = clear + 2;
                        width = initial_width;
                        limit = clear << 1;
                        continue 'symbols;
                    }
                    width += 1;
                    limit <<= 1;
                }
                // The assigned code is never zero, even when the key is.
                table[slot] = tag | u32::from(next);
                next += 1;
            }
            pending = Some(prefix);
        }
        if let Some(prefix) = pending {
            bits.code(prefix, width)?;
        }
        // The final prefix has caught the decoder up to the encoder's table.
        let end_width = width + u8::from(next == limit && limit < 4096);
        bits.code(clear + 1, end_width)?;
        bits.finish()
    }

    fn encode_repeated<S: BitSink>(
        pixel: u8,
        mut remaining: usize,
        minimum: u8,
        sink: &mut S,
    ) -> Result<(), Error> {
        let clear = 1u16 << minimum;
        let mut bits = BitWriter {
            sink,
            bits: 0,
            count: 0,
        };
        bits.code(clear, minimum + 1)?;
        // Each insertion extends the longest run by one. The first run
        // is a literal, then length n takes dictionary code CLEAR + n.
        let code = |length| {
            if length == 1 {
                u16::from(pixel)
            } else {
                clear + length
            }
        };
        let mut longest = 1;
        while remaining > usize::from(longest) {
            bits.code(code(longest), (clear + longest).ilog2() as u8 + 1)?;
            remaining -= usize::from(longest);
            if clear + longest == 4095 {
                bits.code(clear, 12)?;
                longest = 1;
            } else {
                longest += 1;
            }
        }
        bits.code(code(remaining as u16), (clear + longest).ilog2() as u8 + 1)?;
        bits.code(clear + 1, (clear + longest + 1).min(4095).ilog2() as u8 + 1)?;
        bits.finish()
    }
}

// The highest bit set in any index determines the required alphabet width.
pub(crate) fn index_bits(indices: &[u8]) -> u8 {
    let mut a0 = 0u64;
    let mut a1 = 0u64;
    let mut a2 = 0u64;
    let mut a3 = 0u64;
    let (blocks, rest) = indices.as_chunks::<32>();
    for block in blocks {
        let (w, _) = block.as_chunks::<8>();
        a0 |= u64::from_ne_bytes(w[0]);
        a1 |= u64::from_ne_bytes(w[1]);
        a2 |= u64::from_ne_bytes(w[2]);
        a3 |= u64::from_ne_bytes(w[3]);
    }
    let mut word = (a0 | a1) | (a2 | a3);
    let (words, tail) = rest.as_chunks::<8>();
    for &w in words {
        word |= u64::from_ne_bytes(w);
    }
    let mut bits = 0u8;
    for &index in tail {
        bits |= index;
    }
    word |= word >> 32;
    word |= word >> 16;
    word |= word >> 8;
    bits | (word as u8)
}

// Return the samples still needing an OR scan, or None for a long solid run.
pub(crate) fn nonuniform_suffix(indices: &[u8]) -> Option<&[u8]> {
    if indices.len() < 32 || indices[0] != indices[1] {
        return Some(indices);
    }
    let pixel = indices[0];
    let (chunks, tail) = indices.as_chunks::<16>();
    if let Some(chunk) = chunks.iter().position(|chunk| *chunk != [pixel; 16]) {
        Some(&indices[chunk * 16..])
    } else if tail.iter().all(|&index| index == pixel) {
        None
    } else {
        Some(tail)
    }
}

struct BitWriter<'a, S: BitSink> {
    sink: &'a mut S,
    bits: u64,
    count: u8,
}
impl<S: BitSink> BitWriter<'_, S> {
    #[inline(always)]
    fn code(&mut self, code: u16, width: u8) -> Result<(), Error> {
        self.bits |= u64::from(code) << self.count;
        self.count += width;
        // At most 47 buffered bits plus a 12-bit code fit in u64. Flush six
        // bytes at a time to amortize fallible growth across more codes.
        if self.count >= 48 {
            self.sink.write_chunk(self.bits)?;
            self.bits >>= 48;
            self.count -= 48;
        }
        Ok(())
    }
    #[inline]
    fn finish(self) -> Result<(), Error> {
        if self.count != 0 {
            self.sink
                .write_tail(self.bits, usize::from(self.count.div_ceil(8)))?;
        }
        Ok(())
    }
}

pub fn decode(input: &[u8], minimum: u8, expected: usize) -> Result<Vec<u8>, Error> {
    let mut decoder = Decoder::new();
    decoder.reset(minimum)?;
    let mut output = Vec::new();
    reserve(&mut output, expected)?;
    decoder.update(input, &mut output, expected)?;
    if !decoder.ended() || output.len() != expected {
        return Err(Error::Invalid("incomplete LZW image"));
    }
    Ok(output)
}
pub fn encode(input: &[u8], minimum: u8) -> Result<Vec<u8>, Error> {
    let mut output = Vec::new();
    Encoder::new().encode(input, minimum, &mut output)?;
    Ok(output)
}
