//! Native packed prefix trees for the ISO Layer III pair and count1 codebooks.
use crate::{Error, bits::BitReader};
#[path = "huffman_tables.rs"]
mod tables;

const PREFIX_BITS: usize = 8;
const LEAF: u16 = 0x8000;
const SIGNED_PAIR: u32 = 1 << 31;

const PAIR2: [u16; 256] = {
    let mut row = [1 << 8; 256];
    let mut i = 0;
    while i < tables::PAIR2.len() {
        row[i] = tables::PAIR2[i];
        i += 1;
    }
    row
};

static PAIR_PREFIXES: [[u32; 1 << PREFIX_BITS]; 25] = {
    let mut rows = [[0; 1 << PREFIX_BITS]; 25];
    let mut book = 5;
    while book < rows.len() {
        if book != 14 {
            let mut prefix = 0;
            while prefix < rows[book].len() {
                let (mut node, mut used) = if book < 24 {
                    (tables::ROOTS[book], 0)
                } else {
                    let entry = tables::ESCAPE_PREFIX[prefix >> (PREFIX_BITS - 5)];
                    if entry & LEAF != 0 {
                        (entry & 0x80ff, ((entry >> 8) & 7) as usize)
                    } else {
                        (entry, 5)
                    }
                };
                while node & LEAF == 0 && used < PREFIX_BITS {
                    let bit = (prefix >> (PREFIX_BITS - 1 - used)) & 1;
                    node = tables::NODES[node as usize][bit];
                    used += 1;
                }
                rows[book][prefix] = if node & LEAF == 0 {
                    node as u32
                } else {
                    pair_entry(node, book, prefix, used)
                };
                prefix += 1;
            }
        }
        book += 1;
    }
    rows
};

static COUNT1_A: [u16; 256] = {
    let mut row = [0; 256];
    let mut prefix = 0;
    while prefix < 128 {
        let entry = tables::COUNT1[(prefix >> 2) & 31];
        let layout = tables::SIGN_LAYOUT[(entry & 255) as usize];
        let sign_bits = (layout & 7) as usize;
        let used = 1 + (entry >> 8) as usize + sign_bits;
        if used <= 8 {
            let signs = (prefix >> (8 - used)) & ((1 << sign_bits) - 1);
            row[prefix] = ((used as u16) << 8) | ((layout >> 3) + signs as u16);
        }
        prefix += 1;
    }
    while prefix < row.len() {
        row[prefix] = 1 << 8;
        prefix += 1;
    }
    row
};

const fn pair_entry(node: u16, book: usize, prefix: usize, mut used: usize) -> u32 {
    let mut x = ((node >> 4) & 15) as i8;
    let mut y = (node & 15) as i8;
    let sign_bits = (x != 0) as usize + (y != 0) as usize;
    if used + sign_bits > PREFIX_BITS || (book >= 16 && (x == 15 || y == 15)) {
        return node as u32 | ((used as u32) << 8);
    }
    if x != 0 {
        used += 1;
        if prefix >> (PREFIX_BITS - used) & 1 != 0 {
            x = -x;
        }
    }
    if y != 0 {
        used += 1;
        if prefix >> (PREFIX_BITS - used) & 1 != 0 {
            y = -y;
        }
    }
    SIGNED_PAIR | ((used as u32) << 16) | ((y as u8 as u32) << 8) | (x as u8 as u32)
}

#[inline(always)]
fn symbol(bits: &mut BitReader<'_>, mut node: u16) -> Result<u8, Error> {
    loop {
        let next = tables::NODES[node as usize][usize::from(bits.flag()?)];
        if next & LEAF != 0 {
            return Ok(next as u8);
        }
        node = next;
    }
}
#[inline(always)]
fn signed(bits: &mut BitReader<'_>, magnitude: u16) -> Result<i16, Error> {
    if magnitude != 0 && bits.flag()? {
        Ok(-(magnitude as i16))
    } else {
        Ok(magnitude as i16)
    }
}

/// Decodes one pair, including linbits and signs. Failure is cursor-atomic.
/// Book zero emits two zeros without consuming bits. Books 4 and 14 are invalid
/// only when a coded pair actually requests them; unused region ids are ignored.
#[inline(always)]
pub fn pair(bits: &mut BitReader<'_>, book: u8) -> Result<[i16; 2], Error> {
    match book {
        0 => Ok([0; 2]),
        1 => pair1(bits),
        2 => small_pair(bits, &PAIR2),
        3 => small_pair(bits, &tables::PAIR3),
        4 | 14 | 32.. => Err(Error::Invalid("Layer III pair codebook")),
        _ => prefix_pair(
            bits,
            &PAIR_PREFIXES[usize::from(book.min(24))],
            tables::LINBITS[book as usize],
        ),
    }
}

/// Register-resident MSB-first bit buffer for bulk Layer III Huffman decoding.
/// Keeps up to 64 physical bits in a single register (`word`, left-aligned,
/// unused low bits always zero) and checks logical `rem` (`end - position`)
/// without per-symbol byte-swaps or slice bounds checks.
struct FastBits<'a> {
    data: &'a [u8],
    byte_pos: usize,
    word: u64,
    avail: u32,
    rem: usize,
    end: usize,
}

impl<'a> FastBits<'a> {
    #[inline(always)]
    fn new(bits: &BitReader<'a>) -> Self {
        let (data, position, end) = bits.raw_parts();
        let mut fb = Self {
            data,
            byte_pos: position >> 3,
            word: 0,
            avail: 0,
            rem: end - position,
            end,
        };
        let bit_off = (position & 7) as u32;
        if fb.byte_pos + 8 <= data.len() {
            let raw = u64::from_be_bytes(data[fb.byte_pos..fb.byte_pos + 8].try_into().unwrap());
            fb.word = raw << bit_off;
            fb.avail = 64 - bit_off;
            fb.byte_pos += 8;
        } else {
            let mut raw = 0u64;
            let mut shift = 56u32;
            while fb.byte_pos < data.len() {
                raw |= u64::from(data[fb.byte_pos]) << shift;
                fb.byte_pos += 1;
                fb.avail += 8;
                shift = shift.saturating_sub(8);
            }
            if bit_off < fb.avail {
                fb.word = raw << bit_off;
                fb.avail -= bit_off;
            } else {
                fb.word = 0;
                fb.avail = 0;
            }
        }
        fb
    }

    #[inline(always)]
    fn position(&self) -> usize {
        self.end - self.rem
    }

    #[inline(always)]
    fn refill(&mut self) {
        if self.avail <= 32 {
            if self.byte_pos + 4 <= self.data.len() {
                let next = u32::from_be_bytes(
                    self.data[self.byte_pos..self.byte_pos + 4]
                        .try_into()
                        .unwrap(),
                );
                self.word |= u64::from(next) << (32 - self.avail);
                self.avail += 32;
                self.byte_pos += 4;
            } else {
                while self.avail <= 56 && self.byte_pos < self.data.len() {
                    self.word |= u64::from(self.data[self.byte_pos]) << (56 - self.avail);
                    self.avail += 8;
                    self.byte_pos += 1;
                }
            }
        }
    }

    #[inline(always)]
    fn peek8(&self) -> usize {
        (self.word >> 56) as usize
    }

    #[inline(always)]
    fn consume(&mut self, n: u32) -> Result<(), Error> {
        debug_assert!(n <= 16);
        let count = n as usize;
        if count > self.rem {
            return Err(Error::Truncated);
        }
        self.word <<= n;
        self.avail -= n;
        self.rem -= count;
        Ok(())
    }

    #[inline(always)]
    fn read_flag(&mut self) -> Result<bool, Error> {
        if self.rem == 0 {
            return Err(Error::Truncated);
        }
        if self.avail == 0 {
            self.refill();
        }
        let bit = (self.word >> 63) != 0;
        self.word <<= 1;
        self.avail -= 1;
        self.rem -= 1;
        Ok(bit)
    }

    #[inline(always)]
    fn read_bits(&mut self, n: u32) -> Result<u32, Error> {
        let count = n as usize;
        if count > self.rem {
            return Err(Error::Truncated);
        }
        if self.avail < n {
            self.refill();
        }
        let value = (self.word >> (64 - n)) as u32;
        self.word <<= n;
        self.avail -= n;
        self.rem -= count;
        Ok(value)
    }

    #[inline(always)]
    fn walk_tree(&mut self, mut node: u16) -> Result<u8, Error> {
        loop {
            let bit = usize::from(self.read_flag()?);
            let next = tables::NODES[node as usize][bit];
            if next & LEAF != 0 {
                return Ok(next as u8);
            }
            node = next;
        }
    }

    #[inline(always)]
    fn read_signed(&mut self, magnitude: u16) -> Result<i16, Error> {
        if magnitude != 0 && self.read_flag()? {
            Ok(-(magnitude as i16))
        } else {
            Ok(magnitude as i16)
        }
    }
}

/// Decodes all three big_values regions and the count1 tail using a single
/// register-resident bit buffer, zeroing any uncoded tail of `output`.
pub(crate) fn decode_granule(
    bits: &mut BitReader<'_>,
    table_select: [u8; 3],
    boundaries: [usize; 4],
    count1_table: bool,
    output: &mut [i16; 576],
) -> Result<usize, Error> {
    let mut fb = FastBits::new(bits);
    let pairs = output.as_chunks_mut::<2>().0;
    for (&book, range) in table_select.iter().zip(boundaries.windows(2)) {
        decode_pair_slice(&mut fb, book, &mut pairs[range[0] / 2..range[1] / 2])?;
    }
    let limit = boundaries[3];
    let decoded_count1 = decode_count1_slice(
        &mut fb,
        count1_table,
        output[limit..].as_chunks_mut::<4>().0,
    );
    let line = limit + decoded_count1;
    output[line..].fill(0);
    bits.set_position(fb.position());
    Ok(line)
}

#[inline(always)]
fn decode_pair_slice(
    fb: &mut FastBits<'_>,
    book: u8,
    output: &mut [[i16; 2]],
) -> Result<(), Error> {
    if output.is_empty() {
        return Ok(());
    }
    if book == 0 {
        output.fill([0, 0]);
        return Ok(());
    }
    match book {
        1 => {
            for pair in output {
                fb.refill();
                let entry = tables::PAIR1[fb.peek8() >> 3];
                fb.consume(entry >> 16)?;
                *pair = [entry as u8 as i8 as i16, (entry >> 8) as u8 as i8 as i16];
            }
        }
        2 => {
            for pair in output {
                fb.refill();
                let entry = PAIR2[fb.peek8()];
                fb.consume(u32::from(entry >> 8))?;
                *pair = [((entry << 13) as i16) >> 13, ((entry << 10) as i16) >> 13];
            }
        }
        3 => {
            for pair in output {
                fb.refill();
                let entry = tables::PAIR3[fb.peek8()];
                fb.consume(u32::from(entry >> 8))?;
                *pair = [((entry << 13) as i16) >> 13, ((entry << 10) as i16) >> 13];
            }
        }
        4 | 14 | 32.. => return Err(Error::Invalid("Layer III pair codebook")),
        _ => {
            let table = &PAIR_PREFIXES[usize::from(book.min(24))];
            let lin = u32::from(tables::LINBITS[book as usize]);
            for pair in output {
                fb.refill();
                let entry = table[fb.peek8()];
                if entry & SIGNED_PAIR != 0 {
                    fb.consume((entry >> 16) & 15)?;
                    *pair = [entry as u8 as i8 as i16, (entry >> 8) as u8 as i8 as i16];
                    continue;
                }
                let raw = entry as u16;
                let value = if raw & LEAF != 0 {
                    fb.consume(u32::from((raw & !LEAF) >> 8))?;
                    raw as u8
                } else {
                    fb.consume(PREFIX_BITS as u32)?;
                    fb.walk_tree(raw)?
                };
                let mut x = (value >> 4) as u16;
                let mut y = (value & 15) as u16;
                if x == 15 && lin != 0 {
                    x += fb.read_bits(lin)? as u16;
                }
                let x = fb.read_signed(x)?;
                if y == 15 && lin != 0 {
                    y += fb.read_bits(lin)? as u16;
                }
                let y = fb.read_signed(y)?;
                *pair = [x, y];
            }
        }
    }
    Ok(())
}

#[inline(always)]
fn decode_count1_slice(
    fb: &mut FastBits<'_>,
    table_b: bool,
    output: &mut [[i16; 4]],
) -> usize {
    if output.is_empty() || fb.rem == 0 {
        return 0;
    }
    let mut decoded = 0usize;
    if table_b {
        for quad in output {
            if fb.rem == 0 {
                break;
            }
            fb.refill();
            let entry = tables::COUNT1_B[fb.peek8()];
            let used = u32::from(entry >> 8);
            if used as usize > fb.rem {
                break;
            }
            fb.word <<= used;
            fb.avail -= used;
            fb.rem -= used as usize;
            *quad = tables::COUNT1_SIGNS[(entry & 255) as usize];
            decoded += 4;
        }
    } else {
        for quad in output {
            if fb.rem == 0 {
                break;
            }
            fb.refill();
            let prefix = fb.peek8();
            let entry = COUNT1_A[prefix];
            if entry != 0 {
                let used = u32::from(entry >> 8);
                if used as usize > fb.rem {
                    break;
                }
                fb.word <<= used;
                fb.avail -= used;
                fb.rem -= used as usize;
                *quad = tables::COUNT1_SIGNS[(entry & 255) as usize];
                decoded += 4;
                continue;
            }
            let c1 = tables::COUNT1[(prefix >> 2) & 31];
            let code_bits = 1 + u32::from(c1 >> 8);
            let layout = tables::SIGN_LAYOUT[(c1 & 255) as usize];
            let sign_bits = u32::from(layout & 7);
            let total = code_bits + sign_bits;
            if total as usize > fb.rem {
                break;
            }
            let signs = if sign_bits == 0 {
                0
            } else {
                ((fb.word << code_bits) >> (64 - sign_bits)) as usize
            };
            fb.word <<= total;
            fb.avail -= total;
            fb.rem -= total as usize;
            *quad = tables::COUNT1_SIGNS[usize::from(layout >> 3) + signs];
            decoded += 4;
        }
    }
    decoded
}

#[inline(always)]
fn pair1(bits: &mut BitReader<'_>) -> Result<[i16; 2], Error> {
    let entry = tables::PAIR1[bits.huffman_prefix() >> 3];
    bits.skip((entry >> 16) as usize)?;
    Ok([entry as u8 as i8 as i16, (entry >> 8) as u8 as i8 as i16])
}

#[inline(always)]
fn small_pair(bits: &mut BitReader<'_>, table: &[u16; 256]) -> Result<[i16; 2], Error> {
    let entry = table[bits.huffman_prefix()];
    bits.skip((entry >> 8) as usize)?;
    Ok([((entry << 13) as i16) >> 13, ((entry << 10) as i16) >> 13])
}

#[inline(always)]
fn prefix_pair(
    bits: &mut BitReader<'_>,
    table: &[u32; 1 << PREFIX_BITS],
    lin: u8,
) -> Result<[i16; 2], Error> {
    let entry = table[bits.huffman_prefix()];
    if entry & SIGNED_PAIR != 0 {
        bits.skip(((entry >> 16) & 15) as usize)?;
        return Ok([entry as u8 as i8 as i16, (entry >> 8) as u8 as i8 as i16]);
    }
    let entry = entry as u16;
    let mut cursor = *bits;
    let value = if entry & LEAF != 0 {
        cursor.skip(((entry & !LEAF) >> 8) as usize)?;
        entry as u8
    } else {
        cursor.skip(PREFIX_BITS)?;
        symbol(&mut cursor, entry)?
    };
    let mut x = (value >> 4) as u16;
    let mut y = (value & 15) as u16;
    if x == 15 && lin != 0 {
        x += cursor.read(u32::from(lin))? as u16;
    }
    let x = signed(&mut cursor, x)?;
    if y == 15 && lin != 0 {
        y += cursor.read(u32::from(lin))? as u16;
    }
    let y = signed(&mut cursor, y)?;
    *bits = cursor;
    Ok([x, y])
}

/// Decodes a count1 quadruple and its nonzero signs. An incomplete final symbol
/// leaves the cursor untouched so the granule parser can discard stuffing bits.
#[inline(always)]
pub fn quad(bits: &mut BitReader<'_>, table_b: bool) -> Result<[i16; 4], Error> {
    let prefix = bits.huffman_prefix();
    if table_b {
        let entry = tables::COUNT1_B[prefix];
        bits.skip((entry >> 8) as usize)?;
        return Ok(tables::COUNT1_SIGNS[(entry & 255) as usize]);
    }
    let entry = COUNT1_A[prefix];
    if entry != 0 {
        bits.skip((entry >> 8) as usize)?;
        return Ok(tables::COUNT1_SIGNS[(entry & 255) as usize]);
    }
    let mut cursor = *bits;
    let entry = tables::COUNT1[(prefix >> 2) & 31];
    cursor.skip(1 + (entry >> 8) as usize)?;
    let layout = tables::SIGN_LAYOUT[(entry & 255) as usize];
    let width = usize::from(layout & 7);
    let signs = cursor.huffman_prefix() >> (8 - width);
    cursor.skip(width)?;
    let output = tables::COUNT1_SIGNS[usize::from(layout >> 3) + signs];
    *bits = cursor;
    Ok(output)
}
