//! QR Code Model 2 text and binary encoding, with automatic version/mask
//! selection and error correction. The symbol is kept as packed rows.
//! Model 2 parameters and mask-scoring semantics follow Project Nayuki's
//! MIT-licensed reference (see LICENSE-qr-MIT).
mod tables;
use tables::{ECC_CODEWORDS_PER_BLOCK, NUM_ERROR_CORRECTION_BLOCKS};

const MAX_SIZE: usize = 177;
const SMALL_MAX_SIZE: usize = 64;
const SMALL_MAX_RAW_CODEWORDS: usize = 404;
const SMALL_MAX_DATA_CODEWORDS: usize = 324;
const MED_MAX_SIZE: usize = 128;
const MED_MAX_RAW_CODEWORDS: usize = 1_828;
const MED_MAX_DATA_CODEWORDS: usize = 1_468;
const MAX_RAW_CODEWORDS: usize = 3_706;
const MAX_DATA_CODEWORDS: usize = 2_956;
type Line = [u64; 3];

#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd)]
#[repr(u8)]
pub enum QrCodeEcc {
    Low,
    Medium,
    Quartile,
    High,
}
impl QrCodeEcc {
    const ALL: [Self; 4] = [Self::Low, Self::Medium, Self::Quartile, Self::High];
    const fn format_bits(self) -> u32 {
        match self {
            Self::Low => 1,
            Self::Medium => 0,
            Self::Quartile => 3,
            Self::High => 2,
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum DataTooLong {
    SegmentTooLong,
    DataOverCapacity(usize, usize),
}
impl std::fmt::Display for DataTooLong {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::SegmentTooLong => f.write_str("Segment too long"),
            Self::DataOverCapacity(bits, capacity) => write!(
                f,
                "Data length = {bits} bits, Max capacity = {capacity} bits"
            ),
        }
    }
}
impl std::error::Error for DataTooLong {}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct QrCode {
    version: u8,
    ecc: QrCodeEcc,
    mask: u8,
    rows: Vec<Line>,
}
impl QrCode {
    /// The same single-segment mode selection as the reference: numeric,
    /// alphanumeric, UTF-8 bytes, or no segment for the empty string.
    pub fn encode_text(text: &str, ecc: QrCodeEcc) -> Result<Self, DataTooLong> {
        let bytes = text.as_bytes();
        let mode = if bytes.is_empty() {
            Mode::Empty
        } else if bytes.iter().all(u8::is_ascii_digit) {
            Mode::Numeric
        } else if bytes.iter().all(|&b| ALNUM[usize::from(b)] != 255) {
            Mode::Alphanumeric
        } else {
            Mode::Byte
        };
        Self::encode(bytes, mode, ecc)
    }
    pub fn encode_binary(data: &[u8], ecc: QrCodeEcc) -> Result<Self, DataTooLong> {
        Self::encode(data, Mode::Byte, ecc)
    }
    fn encode(bytes: &[u8], mode: Mode, mut ecc: QrCodeEcc) -> Result<Self, DataTooLong> {
        let len = bytes.len();
        if len >= (1usize << mode.count_bits(40)) && mode != Mode::Empty {
            return Err(DataTooLong::SegmentTooLong);
        }
        let payload_bits = mode.payload_bits(len);
        let mut version = 1;
        let used = loop {
            let count_bits = mode.count_bits(version);
            let used = if mode == Mode::Empty {
                0
            } else {
                4 + count_bits + payload_bits
            };
            if (mode == Mode::Empty || len < (1usize << count_bits))
                && used <= data_codewords(version, ecc) * 8
            {
                break used;
            }
            if version == 40 {
                return Err(DataTooLong::DataOverCapacity(
                    used,
                    data_codewords(version, ecc) * 8,
                ));
            }
            version += 1;
        };
        // Increase correction level only when it does not increase version.
        for higher in QrCodeEcc::ALL {
            if higher > ecc && used <= data_codewords(version, higher) * 8 {
                ecc = higher;
            }
        }
        let size = 4 * version + 17;
        let (selected, rows) = if size <= SMALL_MAX_SIZE {
            encode_sized::<SMALL_MAX_SIZE, 1, SMALL_MAX_DATA_CODEWORDS, SMALL_MAX_RAW_CODEWORDS>(
                bytes, mode, version, ecc, used, size,
            )
        } else if size <= MED_MAX_SIZE {
            encode_sized::<MED_MAX_SIZE, 2, MED_MAX_DATA_CODEWORDS, MED_MAX_RAW_CODEWORDS>(
                bytes, mode, version, ecc, used, size,
            )
        } else {
            encode_sized::<MAX_SIZE, 3, MAX_DATA_CODEWORDS, MAX_RAW_CODEWORDS>(
                bytes, mode, version, ecc, used, size,
            )
        };
        Ok(Self {
            version: version as u8,
            ecc,
            mask: selected,
            rows,
        })
    }
    pub const fn version(&self) -> u8 {
        self.version
    }
    pub fn size(&self) -> i32 {
        self.rows.len() as i32
    }
    pub const fn mask(&self) -> u8 {
        self.mask
    }
    pub const fn error_correction_level(&self) -> QrCodeEcc {
        self.ecc
    }

    #[inline]
    pub fn get_module(&self, x: i32, y: i32) -> bool {
        let x = x as usize;
        self.rows
            .get(y as usize)
            .is_some_and(|row| x < self.rows.len() && bit_is_set(row, x))
    }

    /// Runs of dark modules in left-to-right order, as half-open x ranges.
    /// An out-of-bounds row is empty, just as get_module is light.
    pub fn dark_runs(&self, y: i32) -> DarkRuns<'_> {
        DarkRuns {
            row: self.rows.get(y as usize),
            size: self.rows.len(),
            next: 0,
        }
    }
}

pub struct DarkRuns<'a> {
    row: Option<&'a Line>,
    size: usize,
    next: usize,
}
impl Iterator for DarkRuns<'_> {
    type Item = (i32, i32);
    fn next(&mut self) -> Option<Self::Item> {
        let row = self.row?;
        let start = next_bit(row, self.size, self.next, true);
        if start == self.size {
            return None;
        }
        let end = next_bit(row, self.size, start, false);
        self.next = end;
        Some((start as i32, end as i32))
    }
}
#[inline]
fn next_bit(row: &Line, size: usize, start: usize, dark: bool) -> usize {
    if start >= size {
        return size;
    }
    let mut word = start / 64;
    let invert = if dark { 0 } else { u64::MAX };
    let mut bits = (row[word] ^ invert) & (u64::MAX << (start % 64));
    loop {
        if bits != 0 {
            return (word * 64 + bits.trailing_zeros() as usize).min(size);
        }
        word += 1;
        if word * 64 >= size {
            return size;
        }
        bits = row[word] ^ invert;
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Mode {
    Empty,
    Numeric,
    Alphanumeric,
    Byte,
}
impl Mode {
    fn count_bits(self, version: usize) -> usize {
        let range = (version + 7) / 17;
        match self {
            Self::Empty => 0,
            Self::Numeric => [10, 12, 14][range],
            Self::Alphanumeric => [9, 11, 13][range],
            Self::Byte => [8, 16, 16][range],
        }
    }
    fn indicator(self) -> u32 {
        match self {
            Self::Empty => 0,
            Self::Numeric => 1,
            Self::Alphanumeric => 2,
            Self::Byte => 4,
        }
    }
    fn payload_bits(self, len: usize) -> usize {
        match self {
            Self::Empty => 0,
            Self::Numeric => len / 3 * 10 + [0, 4, 7][len % 3],
            Self::Alphanumeric => len / 2 * 11 + len % 2 * 6,
            Self::Byte => len * 8,
        }
    }
}
const ALNUM: [u8; 256] = {
    let mut table = [255; 256];
    let alphabet = b"0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZ $%*+-./:";
    let mut i = 0;
    while i < alphabet.len() {
        table[alphabet[i] as usize] = i as u8;
        i += 1;
    }
    table
};

fn raw_codewords(version: usize) -> usize {
    let mut modules = (16 * version + 128) * version + 64;
    if version >= 2 {
        let align = version / 7 + 2;
        modules -= (25 * align - 10) * align - 55;
        if version >= 7 {
            modules -= 36;
        }
    }
    modules / 8
}
fn block_params(version: usize, ecc: QrCodeEcc) -> (usize, usize) {
    (
        NUM_ERROR_CORRECTION_BLOCKS[ecc as usize][version] as usize,
        ECC_CODEWORDS_PER_BLOCK[ecc as usize][version] as usize,
    )
}
fn data_codewords(version: usize, ecc: QrCodeEcc) -> usize {
    let (blocks, degree) = block_params(version, ecc);
    raw_codewords(version) - blocks * degree
}

struct BitWriter<'a> {
    bytes: &'a mut [u8],
    pos: usize,
}
impl BitWriter<'_> {
    #[inline]
    fn push(&mut self, value: u32, mut count: usize) {
        while count != 0 {
            let room = 8 - self.pos % 8;
            let n = room.min(count);
            count -= n;
            self.bytes[self.pos / 8] |=
                (((value >> count) & ((1u32 << n) - 1)) << (room - n)) as u8;
            self.pos += n;
        }
    }
}
fn make_data_into(
    bytes: &[u8],
    mode: Mode,
    version: usize,
    ecc: QrCodeEcc,
    used: usize,
    data: &mut [u8],
) {
    let capacity = data.len();
    debug_assert_eq!(capacity, data_codewords(version, ecc));
    let mut w = BitWriter {
        bytes: data,
        pos: 0,
    };
    if mode != Mode::Empty {
        w.push(mode.indicator(), 4);
        w.push(bytes.len() as u32, mode.count_bits(version));
        match mode {
            Mode::Numeric => {
                for chunk in bytes.chunks(3) {
                    let mut value = 0u32;
                    for &digit in chunk {
                        value = value * 10 + u32::from(digit - b'0');
                    }
                    w.push(value, [0, 4, 7, 10][chunk.len()]);
                }
            }
            Mode::Alphanumeric => {
                let (pairs, tail) = bytes.as_chunks::<2>();
                for &[a, b] in pairs {
                    w.push(
                        u32::from(ALNUM[a as usize]) * 45 + u32::from(ALNUM[b as usize]),
                        11,
                    );
                }
                if let Some(&b) = tail.first() {
                    w.push(u32::from(ALNUM[b as usize]), 6);
                }
            }
            Mode::Byte => {
                for &byte in bytes {
                    w.push(u32::from(byte), 8);
                }
            }
            Mode::Empty => unreachable!(),
        }
    }
    debug_assert_eq!(w.pos, used);
    // The buffer is already zero: the terminator and byte alignment cost no writes.
    let start = (used + (capacity * 8 - used).min(4)).div_ceil(8);
    for (i, b) in data[start..].iter_mut().enumerate() {
        *b = if i % 2 == 0 { 0xec } else { 0x11 };
    }
}

const fn gf_mul(a: u8, mut b: u8) -> u8 {
    let mut a = a;
    let mut out = 0;
    while b != 0 {
        if b & 1 != 0 {
            out ^= a;
        }
        a = (a << 1) ^ if a & 128 != 0 { 0x1d } else { 0 };
        b >>= 1;
    }
    out
}
// The 64 KiB GF(256) multiplication table replaces eight serial bit
// operations per coefficient; generated at compile time, not on first use.
static GF_MUL: [[u8; 256]; 256] = {
    let mut table = [[0; 256]; 256];
    let mut a = 0;
    while a < 256 {
        let mut b = 1;
        while b < 256 {
            let previous = table[a][b >> 1];
            table[a][b] = ((previous << 1) ^ if previous & 128 != 0 { 0x1d } else { 0 })
                ^ if b & 1 != 0 { a as u8 } else { 0 };
            b += 1;
        }
        a += 1;
    }
    table
};
static DIVISORS: [[u8; 30]; 31] = {
    let mut table = [[0; 30]; 31];
    let mut degree = 1;
    while degree <= 30 {
        let mut row = [0; 30];
        row[degree - 1] = 1;
        let mut root = 1;
        let mut i = 0;
        while i < degree {
            let mut j = 0;
            while j < degree {
                row[j] = gf_mul(row[j], root) ^ if j + 1 < degree { row[j + 1] } else { 0 };
                j += 1;
            }
            root = gf_mul(root, 2);
            i += 1;
        }
        table[degree] = row;
        degree += 1;
    }
    table
};
fn interleave_into(data: &[u8], version: usize, ecc: QrCodeEcc, result: &mut [u8]) {
    let (blocks, degree) = block_params(version, ecc);
    let raw = result.len();
    debug_assert_eq!(raw, raw_codewords(version));
    let short = raw / blocks - degree;
    let long = raw % blocks;
    let short_blocks = blocks - long;
    let mut start = 0;
    let divisor = &DIVISORS[degree][..degree];
    let last_div = divisor[degree - 1] as usize;
    let head_div = &divisor[..degree - 1];
    // Write directly into the final interleaved stream, without a Vec per block.
    for block in 0..blocks {
        let is_long = block >= short_blocks;
        let len = short + usize::from(is_long);
        let bytes = &data[start..start + len];
        start += len;
        let mut remainder = [0u8; 30];
        let mut step_rs = |byte: u8| {
            let factor = (byte ^ remainder[0]) as usize;
            for (j, &d) in head_div.iter().enumerate() {
                // Indexing by divisor coefficient first keeps the GF_MUL
                // working set at `degree * 256 <= 7.5 KiB` (L1-resident)
                // instead of streaming across the entire 64 KiB table.
                remainder[j] = remainder[j + 1] ^ GF_MUL[d as usize][factor];
            }
            remainder[degree - 1] = GF_MUL[last_div][factor];
        };
        let mut ix = block;
        for &byte in &bytes[..short] {
            result[ix] = byte;
            ix += blocks;
            step_rs(byte);
        }
        if is_long {
            let byte = bytes[short];
            result[short * blocks + block - short_blocks] = byte;
            step_rs(byte);
        }
        let mut ecc_ix = data.len() + block;
        for &byte in &remainder[..degree] {
            result[ecc_ix] = byte;
            ecc_ix += blocks;
        }
    }
    debug_assert_eq!(start, data.len());
}

struct Grid<const MAX_DIM: usize, const WORDS: usize> {
    rows: [[u64; WORDS]; MAX_DIM],
    cols: [[u64; WORDS]; MAX_DIM],
    size: usize,
}
impl<const MAX_DIM: usize, const WORDS: usize> Grid<MAX_DIM, WORDS> {
    #[inline]
    fn new(size: usize) -> Self {
        Self {
            rows: [[0; WORDS]; MAX_DIM],
            cols: [[0; WORDS]; MAX_DIM],
            size,
        }
    }
    #[inline]
    fn set(&mut self, x: usize, y: usize, dark: bool) {
        set_word_bit(&mut self.rows[y], x, dark);
        set_word_bit(&mut self.cols[x], y, dark);
    }
}

#[inline]
fn set_word_bit<const WORDS: usize>(line: &mut [u64; WORDS], i: usize, dark: bool) {
    let shift = i % 64;
    let word = &mut line[i / 64];
    *word = (*word & !(1u64 << shift)) | ((dark as u64) << shift);
}

fn encode_sized<
    const MAX_DIM: usize,
    const WORDS: usize,
    const MAX_DATA: usize,
    const MAX_RAW: usize,
>(
    bytes: &[u8],
    mode: Mode,
    version: usize,
    ecc: QrCodeEcc,
    used: usize,
    size: usize,
) -> (u8, Vec<Line>) {
    let data_len = data_codewords(version, ecc);
    let raw_len = raw_codewords(version);
    let mut data_buf = [0u8; MAX_DATA];
    let mut wire_buf = [0u8; MAX_RAW];
    make_data_into(bytes, mode, version, ecc, used, &mut data_buf[..data_len]);
    interleave_into(
        &data_buf[..data_len],
        version,
        ecc,
        &mut wire_buf[..raw_len],
    );

    let mut base = Grid::<MAX_DIM, WORDS>::new(size);
    let mut functions = Grid::<MAX_DIM, WORDS>::new(size);
    draw_patterns_with(size, version, ecc, |x, y, dark| {
        base.set(x, y, dark);
        functions.set(x, y, true);
    });
    draw_data(&mut base, &functions, &wire_buf[..raw_len]);

    let valid = line_mask_words::<WORDS>(size);
    let mut best = u32::MAX;
    let mut selected = 0u8;
    for mask in 0..8 {
        let score = penalty_masked(&base, &functions, ecc, mask, valid, best);
        // Preserve the reference's first-mask tie break.
        if score < best {
            best = score;
            selected = mask as u8;
        }
    }

    let (row8_diff, col8_diff) = format_diff_lines::<WORDS>(size, ecc, selected);
    let mut rows = Vec::with_capacity(size);
    let mut phase = 0usize;
    let tail_start = size - 8;
    for i in 0..size {
        let rm = ROW_MASKS[selected as usize][phase];
        phase += 1;
        if phase == 12 {
            phase = 0;
        }
        let mut row = [0u64; 3];
        for j in 0..WORDS {
            row[j] = base.rows[i][j] ^ (rm[j] & !functions.rows[i][j] & valid[j]);
        }
        if i < 8 {
            row[0] ^= ((col8_diff[0] >> i) & 1) << 8;
        } else if i == 8 {
            for j in 0..WORDS {
                row[j] ^= row8_diff[j];
            }
        } else if i >= tail_start {
            row[0] ^= ((col8_diff[i / 64] >> (i % 64)) & 1) << 8;
        }
        rows.push(row);
    }
    (selected, rows)
}
#[inline]
fn bit_is_set(line: &Line, i: usize) -> bool {
    (line[i / 64] >> (i % 64)) & 1 != 0
}

fn draw_patterns_with(
    size: usize,
    version: usize,
    ecc: QrCodeEcc,
    mut set: impl FnMut(usize, usize, bool),
) {
    for i in 0..size {
        set(6, i, i % 2 == 0);
        set(i, 6, i % 2 == 0);
    }
    for (x, y) in [(3, 3), (size as i32 - 4, 3), (3, size as i32 - 4)] {
        for dy in -4i32..=4 {
            for dx in -4i32..=4 {
                let xx = (x + dx) as usize;
                let yy = (y + dy) as usize;
                if xx < size && yy < size {
                    let distance = dx.abs().max(dy.abs());
                    set(xx, yy, distance != 2 && distance != 4);
                }
            }
        }
    }
    if version >= 2 {
        let count = version / 7 + 2;
        let step = if version == 32 {
            26
        } else {
            (version * 4 + count * 2 + 1) / (count * 2 - 2) * 2
        };
        let mut positions = [0usize; 7];
        positions[0] = 6;
        for (i, pos) in positions[1..count].iter_mut().enumerate() {
            *pos = size - 7 - (count - 2 - i) * step;
        }
        for i in 0..count {
            for j in 0..count {
                if (i == 0 && (j == 0 || j == count - 1)) || (i == count - 1 && j == 0) {
                    continue;
                }
                for dy in -2i32..=2 {
                    for dx in -2i32..=2 {
                        set(
                            (positions[i] as i32 + dx) as usize,
                            (positions[j] as i32 + dy) as usize,
                            dx.abs().max(dy.abs()) != 1,
                        );
                    }
                }
            }
        }
    }
    format_bits(size, ecc, 0, &mut set);
    if version >= 7 {
        let mut rem = version as u32;
        for _ in 0..12 {
            rem = (rem << 1) ^ ((rem >> 11) * 0x1f25);
        }
        let bits = (version as u32) << 12 | rem;
        for i in 0..18 {
            let dark = (bits >> i) & 1 != 0;
            let a = size - 11 + i % 3;
            let b = i / 3;
            set(a, b, dark);
            set(b, a, dark);
        }
    }
}
fn format_bits_word(ecc: QrCodeEcc, mask: u8) -> u32 {
    let data = ecc.format_bits() << 3 | u32::from(mask);
    let mut rem = data;
    for _ in 0..10 {
        rem = (rem << 1) ^ ((rem >> 9) * 0x537);
    }
    (data << 10 | rem) ^ 0x5412
}
fn format_bits(size: usize, ecc: QrCodeEcc, mask: u8, mut set: impl FnMut(usize, usize, bool)) {
    let bits = format_bits_word(ecc, mask);
    let bit = |i: usize| (bits >> i) & 1 != 0;
    for i in 0..6 {
        set(8, i, bit(i));
    }
    set(8, 7, bit(6));
    set(8, 8, bit(7));
    set(7, 8, bit(8));
    for i in 9..15 {
        set(14 - i, 8, bit(i));
    }
    for i in 0..8 {
        set(size - 1 - i, 8, bit(i));
    }
    for i in 8..15 {
        set(8, size - 15 + i, bit(i));
    }
    set(8, size - 8, true);
}
fn format_diff_lines<const WORDS: usize>(
    size: usize,
    ecc: QrCodeEcc,
    mask: u8,
) -> ([u64; WORDS], [u64; WORDS]) {
    let diff = format_bits_word(ecc, mask) ^ format_bits_word(ecc, 0);
    let mut row8 = [0u64; WORDS];
    let mut col8 = [0u64; WORDS];
    if diff == 0 {
        return (row8, col8);
    }
    let mut set = |x: usize, y: usize, changed: bool| {
        if changed {
            if y == 8 {
                row8[x / 64] |= 1u64 << (x % 64);
            }
            if x == 8 {
                col8[y / 64] |= 1u64 << (y % 64);
            }
        }
    };
    let bit = |i: usize| (diff >> i) & 1 != 0;
    for i in 0..6 {
        set(8, i, bit(i));
    }
    set(8, 7, bit(6));
    set(8, 8, bit(7));
    set(7, 8, bit(8));
    for i in 9..15 {
        set(14 - i, 8, bit(i));
    }
    for i in 0..8 {
        set(size - 1 - i, 8, bit(i));
    }
    for i in 8..15 {
        set(8, size - 15 + i, bit(i));
    }
    (row8, col8)
}
fn draw_data<const MAX_DIM: usize, const WORDS: usize>(
    base: &mut Grid<MAX_DIM, WORDS>,
    functions: &Grid<MAX_DIM, WORDS>,
    bytes: &[u8],
) {
    let size = base.size;
    let total_bits = bytes.len() * 8;
    let mut right = size - 1;
    let mut i = 0;
    while right >= 1 {
        if right == 6 {
            right = 5;
        }
        let left = right - 1;
        let upward = (right + 1) & 2 == 0;
        let r_word = right / 64;
        let r_bit = 1u64 << (right % 64);
        let l_word = left / 64;
        let l_bit = 1u64 << (left % 64);
        let func_r = functions.cols[right];
        let func_l = functions.cols[left];
        let mut col_r = base.cols[right];
        let mut col_l = base.cols[left];
        for vert in 0..size {
            let y = if upward { size - 1 - vert } else { vert };
            let yw = y / 64;
            let yb = 1u64 << (y % 64);
            if func_r[yw] & yb == 0 && i < total_bits {
                if (bytes[i / 8] >> (7 - i % 8)) & 1 != 0 {
                    base.rows[y][r_word] |= r_bit;
                    col_r[yw] |= yb;
                }
                i += 1;
            }
            if func_l[yw] & yb == 0 && i < total_bits {
                if (bytes[i / 8] >> (7 - i % 8)) & 1 != 0 {
                    base.rows[y][l_word] |= l_bit;
                    col_l[yw] |= yb;
                }
                i += 1;
            }
        }
        base.cols[right] = col_r;
        base.cols[left] = col_l;
        right = right.saturating_sub(2);
    }
    debug_assert_eq!(i, total_bits);
}

const fn mask_bit(mask: usize, x: usize, y: usize) -> bool {
    match mask {
        0 => (x + y).is_multiple_of(2),
        1 => y.is_multiple_of(2),
        2 => x.is_multiple_of(3),
        3 => (x + y).is_multiple_of(3),
        4 => (x / 3 + y / 2).is_multiple_of(2),
        5 => x * y % 2 + x * y % 3 == 0,
        6 => (x * y % 2 + x * y % 3).is_multiple_of(2),
        _ => ((x + y) % 2 + x * y % 3).is_multiple_of(2),
    }
}
// All mask rows and columns repeat with a period dividing 12. Apply them
// wordwise to both orientations, without multiplying/modulo per module.
const fn mask_table(transposed: bool) -> [[Line; 12]; 8] {
    let mut table = [[[0; 3]; 12]; 8];
    let mut mask = 0;
    while mask < 8 {
        let mut line = 0;
        while line < 12 {
            let mut i = 0;
            while i < MAX_SIZE {
                let (x, y) = if transposed { (line, i) } else { (i, line) };
                if mask_bit(mask, x, y) {
                    table[mask][line][i / 64] |= 1u64 << (i % 64);
                }
                i += 1;
            }
            line += 1;
        }
        mask += 1;
    }
    table
}
static ROW_MASKS: [[Line; 12]; 8] = mask_table(false);
static COL_MASKS: [[Line; 12]; 8] = mask_table(true);
#[inline]
fn line_mask_words<const WORDS: usize>(size: usize) -> [u64; WORDS] {
    std::array::from_fn(|i| {
        let n = size.saturating_sub(i * 64).min(64);
        if n == 64 { u64::MAX } else { (1u64 << n) - 1 }
    })
}

#[inline]
fn finder_penalty(history: u64) -> u32 {
    // The last seven alternating run lengths are packed into bytes.
    // The middle five (bytes 1..=5) are always completed interior runs
    // (1..=177) whenever this is called after a light run. For n > 25,
    // 7*n > 177 (and even with byte-3 overflow for n >= 86, bytes 1..=5
    // sum to >= 347 > 177), so `history & MASK == n * CORE` can hold only
    // for a genuine n:n:3n:n:n finder core.
    let n = (history >> 8) & 255;
    const CORE: u64 = (1 << 8) | (1 << 16) | (3 << 24) | (1 << 32) | (1 << 40);
    const MASK: u64 = 0x0000_ffff_ffff_ff00;
    if history & MASK == n * CORE {
        let a = history & 255;
        let b = (history >> 48) & 255;
        40 * (u32::from(a >= n * 4 && b >= n) + u32::from(b >= n * 4 && a >= n))
    } else {
        0
    }
}
#[inline]
fn push_run(history: u64, length: usize) -> u64 {
    (history << 8) | length.min(255) as u64
}
#[inline]
fn right_shift_words<const WORDS: usize>(line: [u64; WORDS]) -> [u64; WORDS] {
    let mut out = [0u64; WORDS];
    let mut j = 0;
    while j + 1 < WORDS {
        out[j] = (line[j] >> 1) | (line[j + 1] << 63);
        j += 1;
    }
    out[WORDS - 1] = line[WORDS - 1] >> 1;
    out
}
#[inline]
fn line_penalty_words<const WORDS: usize>(
    line: [u64; WORDS],
    size: usize,
    valid: [u64; WORDS],
) -> u32 {
    let mut trans = [0u64; WORDS];
    let mut carry = 0u64;
    for w in 0..WORDS {
        let word = line[w];
        trans[w] = (word ^ ((word << 1) | carry)) & valid[w];
        carry = word >> 63;
    }
    let mut first_word = 0usize;
    while first_word < WORDS && trans[first_word] == 0 {
        first_word += 1;
    }
    if first_word == WORDS {
        return if size >= 5 { (size - 2) as u32 } else { 0 };
    }
    // Peel the initial light run so the inner loop alternates DARK then LIGHT
    // with no `history == 0` or `if !dark` branch.
    let first_at = first_word * 64 + trans[first_word].trailing_zeros() as usize;
    trans[first_word] &= trans[first_word] - 1;
    let mut score = if first_at >= 5 {
        (first_at - 2) as u32
    } else {
        0
    };
    let mut history = push_run(0, first_at + size);
    let mut dark = true;
    let mut start = first_at;

    for (w, &word_trans) in trans.iter().enumerate() {
        let mut t = word_trans;
        if t == 0 {
            continue;
        }
        let base = w * 64;
        if !dark {
            let at = base + t.trailing_zeros() as usize;
            t &= t - 1;
            let len = at - start;
            if len >= 5 {
                score += (len - 2) as u32;
            }
            history = (history << 8) | len as u64;
            score += finder_penalty(history);
            start = at;
            dark = true;
        }
        while t != 0 {
            let dark_end = base + t.trailing_zeros() as usize;
            t &= t - 1;
            let dark_len = dark_end - start;
            if dark_len >= 5 {
                score += (dark_len - 2) as u32;
            }
            history = (history << 8) | dark_len as u64;
            if t == 0 {
                start = dark_end;
                dark = false;
                break;
            }
            let light_end = base + t.trailing_zeros() as usize;
            t &= t - 1;
            let light_len = light_end - dark_end;
            if light_len >= 5 {
                score += (light_len - 2) as u32;
            }
            history = (history << 8) | light_len as u64;
            score += finder_penalty(history);
            start = light_end;
        }
    }

    let len = size - start;
    if len >= 5 {
        score += (len - 2) as u32;
    }
    if dark {
        history = (history << 8) | len as u64;
        history = (history << 8) | size as u64;
    } else {
        history = push_run(history, len + size);
    }
    score + finder_penalty(history)
}

fn penalty_masked<const MAX_DIM: usize, const WORDS: usize>(
    base: &Grid<MAX_DIM, WORDS>,
    functions: &Grid<MAX_DIM, WORDS>,
    ecc: QrCodeEcc,
    mask: usize,
    valid: [u64; WORDS],
    best: u32,
) -> u32 {
    let size = base.size;
    let tail_start = size - 8;
    let (row8_diff, col8_diff) = format_diff_lines::<WORDS>(size, ecc, mask as u8);
    let mut result = 0u32;
    let mut dark = 0u32;
    let valid_pair = line_mask_words::<WORDS>(size - 1);
    let mut prev = [0u64; WORDS];
    let mut phase = 0usize;
    let row_masks = &ROW_MASKS[mask];
    let col_masks = &COL_MASKS[mask];

    for i in 0..size {
        let rm = row_masks[phase];
        let cm = col_masks[phase];
        phase += 1;
        if phase == 12 {
            phase = 0;
        }
        let mut row = [0u64; WORDS];
        let mut col = [0u64; WORDS];
        for j in 0..WORDS {
            row[j] = base.rows[i][j] ^ (rm[j] & !functions.rows[i][j] & valid[j]);
            col[j] = base.cols[i][j] ^ (cm[j] & !functions.cols[i][j] & valid[j]);
        }
        if i < 8 {
            row[0] ^= ((col8_diff[0] >> i) & 1) << 8;
            col[0] ^= ((row8_diff[0] >> i) & 1) << 8;
        } else if i == 8 {
            for j in 0..WORDS {
                row[j] ^= row8_diff[j];
                col[j] ^= col8_diff[j];
            }
        } else if i >= tail_start {
            let w = i / 64;
            let s = i % 64;
            row[0] ^= ((col8_diff[w] >> s) & 1) << 8;
            col[0] ^= ((row8_diff[w] >> s) & 1) << 8;
        }

        result += line_penalty_words(row, size, valid);
        result += line_penalty_words(col, size, valid);
        for &word in &row {
            dark += word.count_ones();
        }
        if i != 0 {
            let equal: [u64; WORDS] = std::array::from_fn(|j| !(row[j] ^ prev[j]));
            let eq_next = right_shift_words(equal);
            let next = right_shift_words(row);
            for j in 0..WORDS {
                result +=
                    3 * (equal[j] & eq_next[j] & !(row[j] ^ next[j]) & valid_pair[j]).count_ones();
            }
        }
        // Every remaining row/col/2x2/balance contribution is non-negative
        // (since `size * size` is odd, `imbalance >= 10` so balance >= 0).
        if result >= best {
            return result;
        }
        prev = row;
    }
    let total = (size * size) as u32;
    let imbalance = (dark * 20).abs_diff(total * 10);
    result + 10 * (imbalance.div_ceil(total) - 1)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scalar_line_penalty(line: &[bool]) -> u32 {
        let mut runs: Vec<(bool, usize)> = Vec::new();
        for &dark in line {
            if let Some((color, length)) = runs.last_mut()
                && *color == dark
            {
                *length += 1;
            } else {
                runs.push((dark, 1));
            }
        }
        let mut score = runs
            .iter()
            .map(|&(_, n)| if n >= 5 { (n - 2) as u32 } else { 0 })
            .sum::<u32>();
        // Extend the light quiet zone at both ends, without counting it
        // as part of the adjacent-module (N1) penalty.
        if runs[0].0 {
            runs.insert(0, (false, line.len()));
        } else {
            runs[0].1 += line.len();
        }
        if runs.last().unwrap().0 {
            runs.push((false, line.len()));
        } else {
            runs.last_mut().unwrap().1 += line.len();
        }
        for window in runs.windows(7) {
            let n = window[1].1;
            if !window[0].0
                && window[2].1 == n
                && window[3].1 == n * 3
                && window[4].1 == n
                && window[5].1 == n
            {
                if window[0].1 >= n * 4 && window[6].1 >= n {
                    score += 40;
                }
                if window[6].1 >= n * 4 && window[0].1 >= n {
                    score += 40;
                }
            }
        }
        score
    }

    fn compare_line(line: &[bool]) {
        let mut packed = [0; 3];
        for (i, &dark) in line.iter().enumerate() {
            set_word_bit(&mut packed, i, dark);
        }
        let expected = scalar_line_penalty(line);
        assert_eq!(
            line_penalty_words::<3>(packed, line.len(), line_mask_words::<3>(line.len())),
            expected
        );
        if line.len() <= MED_MAX_SIZE {
            assert_eq!(
                line_penalty_words::<2>(
                    [packed[0], packed[1]],
                    line.len(),
                    line_mask_words::<2>(line.len()),
                ),
                expected
            );
        }
        if line.len() <= SMALL_MAX_SIZE {
            assert_eq!(
                line_penalty_words::<1>([packed[0]], line.len(), line_mask_words::<1>(line.len()),),
                expected
            );
        }
    }

    #[test]
    fn packed_penalty_matches_scalar_at_word_and_quiet_zone_boundaries() {
        let mut rng = 0x68c1297bu32;
        for version in 1..=40 {
            let size = version * 4 + 17;
            compare_line(&vec![false; size]);
            compare_line(&vec![true; size]);
            for _ in 0..128 {
                let line = (0..size)
                    .map(|_| {
                        rng ^= rng << 13;
                        rng ^= rng >> 17;
                        rng ^= rng << 5;
                        rng & 1 != 0
                    })
                    .collect::<Vec<_>>();
                compare_line(&line);
            }
            for n in 1..=size / 7 {
                let core = [true, false, true, true, true, false, true]
                    .into_iter()
                    .flat_map(|dark| std::iter::repeat_n(dark, n))
                    .collect::<Vec<_>>();
                for start in [0, (size - core.len()) / 2, size - core.len()] {
                    let mut line = vec![false; size];
                    line[start..start + core.len()].copy_from_slice(&core);
                    compare_line(&line);
                }
            }
        }
    }

    #[test]
    fn generated_multiplication_and_periodic_mask_tables_match_scalar() {
        for (a, row) in GF_MUL.iter().enumerate() {
            for (b, &value) in row.iter().enumerate() {
                assert_eq!(value, gf_mul(a as u8, b as u8));
            }
        }
        for mask in 0..8 {
            for y in 0..MAX_SIZE {
                for x in 0..MAX_SIZE {
                    let expected = mask_bit(mask, x, y);
                    assert_eq!(bit_is_set(&ROW_MASKS[mask][y % 12], x), expected);
                    assert_eq!(bit_is_set(&COL_MASKS[mask][x % 12], y), expected);
                }
            }
        }
    }

    #[test]
    fn masked_encode_matches_explicit_mask_across_word_tiers() {
        // Test boundary versions of all three word tiers:
        // WORDS=1 (v1..v11), WORDS=2 (v12..v27), WORDS=3 (v28..v40).
        for &(len, ecc) in &[
            (10usize, QrCodeEcc::Low), // v1  (size 21, 1 word)
            (320, QrCodeEcc::Low),     // v11 (size 61, 1 word)
            (360, QrCodeEcc::Low),     // v12 (size 65, 2 words)
            (1_450, QrCodeEcc::Low),   // v27 (size 125, 2 words)
            (1_500, QrCodeEcc::Low),   // v28 (size 129, 3 words)
            (2_900, QrCodeEcc::Low),   // v40 (size 177, 3 words)
        ] {
            let payload: Vec<u8> = (0..len).map(|i| ((i * 73 + 19) ^ (i >> 3)) as u8).collect();
            let qr = QrCode::encode_binary(&payload, ecc).expect("payload fits");
            let version = qr.version() as usize;
            let actual_ecc = qr.error_correction_level();
            let size = qr.size() as usize;

            // Rebuild unmasked base + function map and verify every mask's
            // on-the-fly penalty and final symbol match explicit masking.
            let used = 4 + Mode::Byte.count_bits(version) + payload.len() * 8;
            let data_len = data_codewords(version, actual_ecc);
            let raw_len = raw_codewords(version);
            let mut data = vec![0u8; data_len];
            let mut wire = vec![0u8; raw_len];
            make_data_into(&payload, Mode::Byte, version, actual_ecc, used, &mut data);
            interleave_into(&data, version, actual_ecc, &mut wire);

            let mut base = Grid::<MAX_SIZE, 3>::new(size);
            let mut functions = Grid::<MAX_SIZE, 3>::new(size);
            draw_patterns_with(size, version, actual_ecc, |x, y, dark| {
                base.set(x, y, dark);
                functions.set(x, y, true);
            });
            draw_data(&mut base, &functions, &wire);

            let mut best_score = u32::MAX;
            let mut best_mask = 0u8;
            let mut best_grid = vec![vec![false; size]; size];
            let valid = line_mask_words::<3>(size);
            for mask in 0..8usize {
                let mut grid = vec![vec![false; size]; size];
                for (y, row) in grid.iter_mut().enumerate() {
                    for (x, cell) in row.iter_mut().enumerate() {
                        let base_dark = bit_is_set(&base.rows[y], x);
                        let is_func = bit_is_set(&functions.rows[y], x);
                        *cell = base_dark ^ (!is_func && mask_bit(mask, x, y));
                    }
                }
                format_bits(size, actual_ecc, mask as u8, |x, y, dark| {
                    grid[y][x] = dark;
                });
                let mut score = 0u32;
                let mut dark = 0u32;
                for y in 0..size {
                    score += scalar_line_penalty(&grid[y]);
                    let col: Vec<bool> = (0..size).map(|r| grid[r][y]).collect();
                    score += scalar_line_penalty(&col);
                    dark += grid[y].iter().filter(|&&b| b).count() as u32;
                    if y != 0 {
                        for x in 0..size - 1 {
                            let c = grid[y][x];
                            if grid[y][x + 1] == c && grid[y - 1][x] == c && grid[y - 1][x + 1] == c
                            {
                                score += 3;
                            }
                        }
                    }
                }
                let total = (size * size) as u32;
                let imbalance = (dark * 20).abs_diff(total * 10);
                score += 10 * (imbalance.div_ceil(total) - 1);
                assert_eq!(
                    penalty_masked(&base, &functions, actual_ecc, mask, valid, u32::MAX),
                    score,
                    "unpruned penalty mismatch for version {version} mask {mask}"
                );
                if score < best_score {
                    best_score = score;
                    best_mask = mask as u8;
                    best_grid = grid;
                }
            }
            assert_eq!(qr.mask(), best_mask, "mask mismatch for version {version}");
            for (y, row) in best_grid.iter().enumerate() {
                for (x, &expected) in row.iter().enumerate() {
                    assert_eq!(
                        qr.get_module(x as i32, y as i32),
                        expected,
                        "module mismatch at ({x}, {y}) for version {version}"
                    );
                }
            }
        }
    }
}
