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
            row[prefix] = (used as u16) << 8 | ((layout >> 3) as u16 + signs as u16);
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

pub(crate) fn pair_region(
    bits: &mut BitReader<'_>,
    book: u8,
    output: &mut [[i16; 2]],
) -> Result<(), Error> {
    if output.is_empty() || book == 0 {
        return Ok(());
    }
    let mut cursor = *bits;
    match book {
        1 => read_pairs(&mut cursor, output, pair1)?,
        2 => read_pairs(&mut cursor, output, |bits| small_pair(bits, &PAIR2))?,
        3 => read_pairs(&mut cursor, output, |bits| small_pair(bits, &tables::PAIR3))?,
        4 | 14 | 32.. => return Err(Error::Invalid("Layer III pair codebook")),
        _ => {
            let table = &PAIR_PREFIXES[usize::from(book.min(24))];
            let lin = tables::LINBITS[book as usize];
            read_pairs(&mut cursor, output, |bits| prefix_pair(bits, table, lin))?;
        }
    }
    *bits = cursor;
    Ok(())
}

#[inline(always)]
fn read_pairs<'a>(
    bits: &mut BitReader<'a>,
    output: &mut [[i16; 2]],
    mut decode: impl FnMut(&mut BitReader<'a>) -> Result<[i16; 2], Error>,
) -> Result<(), Error> {
    for pair in output {
        *pair = decode(bits)?;
    }
    Ok(())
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
