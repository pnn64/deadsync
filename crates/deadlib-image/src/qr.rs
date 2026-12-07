//! QR Code Model 2 text and binary encoding, with automatic version/mask
//! selection and error correction. The symbol is kept as packed rows.
//! Model 2 parameters and mask-scoring semantics follow Project Nayuki's
//! MIT-licensed reference (see LICENSE-qr-MIT).
mod tables;
use tables::{ECC_CODEWORDS_PER_BLOCK, NUM_ERROR_CORRECTION_BLOCKS};

const MAX_SIZE: usize = 177;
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
        let data = make_data(bytes, mode, version, ecc, used);
        let wire = interleave(&data, version, ecc);
        let size = 4 * version + 17;
        let mut base = Grid::new(size);
        let mut functions = Grid::new(size);
        draw_patterns(&mut base, &mut functions, version, ecc);
        draw_data(&mut base, &functions, &wire);
        let mut candidate = Grid::new(size);
        let mut rows = vec![[0; 3]; size];
        let mut best = u32::MAX;
        let mut selected = 0;
        let valid = line_mask(size);
        for mask in 0..8 {
            apply_mask(&base, &functions, &mut candidate, mask, valid);
            format_bits(size, ecc, mask as u8, |x, y, dark| {
                candidate.set(x, y, dark)
            });
            let score = penalty(&candidate, size, valid);
            // Preserve the reference's first-mask tie break.
            if score < best {
                best = score;
                selected = mask as u8;
                rows.copy_from_slice(&candidate.rows);
            }
        }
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
fn make_data(bytes: &[u8], mode: Mode, version: usize, ecc: QrCodeEcc, used: usize) -> Vec<u8> {
    let capacity = data_codewords(version, ecc);
    let mut data = vec![0; capacity];
    let mut w = BitWriter {
        bytes: &mut data,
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
    data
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
fn interleave(data: &[u8], version: usize, ecc: QrCodeEcc) -> Vec<u8> {
    let (blocks, degree) = block_params(version, ecc);
    let raw = raw_codewords(version);
    let short = raw / blocks - degree;
    let long = raw % blocks;
    let short_blocks = blocks - long;
    let mut result = vec![0; raw];
    let mut start = 0;
    let divisor = &DIVISORS[degree][..degree];
    // Write directly into the final interleaved stream, without a Vec per block.
    for block in 0..blocks {
        let len = short + usize::from(block >= short_blocks);
        let bytes = &data[start..start + len];
        start += len;
        let mut remainder = [0u8; 30];
        for (i, &byte) in bytes.iter().enumerate() {
            let ix = if i < short {
                i * blocks + block
            } else {
                short * blocks + block - short_blocks
            };
            result[ix] = byte;
            let factor = byte ^ remainder[0];
            let products = &GF_MUL[factor as usize];
            for j in 0..degree - 1 {
                remainder[j] = remainder[j + 1] ^ products[divisor[j] as usize];
            }
            remainder[degree - 1] = products[divisor[degree - 1] as usize];
        }
        for (i, &byte) in remainder[..degree].iter().enumerate() {
            result[data.len() + i * blocks + block] = byte;
        }
    }
    debug_assert_eq!(start, data.len());
    result
}

struct Grid {
    rows: Vec<Line>,
    cols: Vec<Line>,
}
impl Grid {
    fn new(size: usize) -> Self {
        Self {
            rows: vec![[0; 3]; size],
            cols: vec![[0; 3]; size],
        }
    }
    #[inline]
    fn set(&mut self, x: usize, y: usize, dark: bool) {
        set_bit(&mut self.rows[y], x, dark);
        set_bit(&mut self.cols[x], y, dark);
    }
}
#[inline]
fn bit_is_set(line: &Line, i: usize) -> bool {
    (line[i / 64] >> (i % 64)) & 1 != 0
}
#[inline]
fn set_bit(line: &mut Line, i: usize, dark: bool) {
    let shift = i % 64;
    let word = &mut line[i / 64];
    *word = (*word & !(1u64 << shift)) | ((dark as u64) << shift);
}

fn draw_patterns(base: &mut Grid, functions: &mut Grid, version: usize, ecc: QrCodeEcc) {
    let size = base.rows.len();
    let mut set = |x: usize, y: usize, dark: bool| {
        base.set(x, y, dark);
        functions.set(x, y, true);
    };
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
fn format_bits(size: usize, ecc: QrCodeEcc, mask: u8, mut set: impl FnMut(usize, usize, bool)) {
    let data = ecc.format_bits() << 3 | u32::from(mask);
    let mut rem = data;
    for _ in 0..10 {
        rem = (rem << 1) ^ ((rem >> 9) * 0x537);
    }
    let bits = (data << 10 | rem) ^ 0x5412;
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
fn draw_data(base: &mut Grid, functions: &Grid, bytes: &[u8]) {
    let size = base.rows.len();
    let mut right = size - 1;
    let mut i = 0;
    while right >= 1 {
        if right == 6 {
            right = 5;
        }
        let upward = (right + 1) & 2 == 0;
        for vert in 0..size {
            let y = if upward { size - 1 - vert } else { vert };
            for x in [right, right - 1] {
                if !bit_is_set(&functions.rows[y], x) && i < bytes.len() * 8 {
                    if (bytes[i / 8] >> (7 - i % 8)) & 1 != 0 {
                        base.set(x, y, true);
                    }
                    i += 1;
                }
            }
        }
        right = right.saturating_sub(2);
    }
    debug_assert_eq!(i, bytes.len() * 8);
}

const fn mask_bit(mask: usize, x: usize, y: usize) -> bool {
    match mask {
        0 => (x + y) % 2 == 0,
        1 => y % 2 == 0,
        2 => x % 3 == 0,
        3 => (x + y) % 3 == 0,
        4 => (x / 3 + y / 2) % 2 == 0,
        5 => x * y % 2 + x * y % 3 == 0,
        6 => (x * y % 2 + x * y % 3) % 2 == 0,
        _ => ((x + y) % 2 + x * y % 3) % 2 == 0,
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
fn line_mask(size: usize) -> Line {
    std::array::from_fn(|i| {
        let n = size.saturating_sub(i * 64).min(64);
        if n == 64 { u64::MAX } else { (1u64 << n) - 1 }
    })
}
fn apply_mask(base: &Grid, functions: &Grid, candidate: &mut Grid, mask: usize, valid: Line) {
    for i in 0..base.rows.len() {
        let row = ROW_MASKS[mask][i % 12];
        let col = COL_MASKS[mask][i % 12];
        candidate.rows[i] =
            std::array::from_fn(|j| base.rows[i][j] ^ (row[j] & !functions.rows[i][j] & valid[j]));
        candidate.cols[i] =
            std::array::from_fn(|j| base.cols[i][j] ^ (col[j] & !functions.cols[i][j] & valid[j]));
    }
}

#[inline]
fn finder_penalty(history: u64) -> u32 {
    // The last seven alternating run lengths are packed into bytes.
    // The middle five must be n:n:3n:n:n, with a light border on both sides.
    // Boundary light runs may saturate at 255; 4*n cannot exceed 100 in
    // a valid 177-module line, so saturation preserves the comparisons.
    let n = (history >> 8) & 255;
    const CORE: u64 = (1 << 8) | (1 << 16) | (3 << 24) | (1 << 32) | (1 << 40);
    const MASK: u64 = 0x0000_ffff_ffff_ff00;
    if n != 0 && n <= MAX_SIZE as u64 / 7 && history & MASK == n * CORE {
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
fn line_penalty(line: Line, size: usize, valid: Line) -> u32 {
    let mut score = 0;
    let mut history = 0;
    let mut dark = false;
    let mut start = 0;
    let mut carry = 0;
    for w in 0..size.div_ceil(64) {
        let word = line[w];
        // A 1 denotes the beginning of a new color run, including the
        // transition from the initial implicit light border at x=0.
        let mut transitions = (word ^ ((word << 1) | carry)) & valid[w];
        carry = word >> 63;
        while transitions != 0 {
            let at = w * 64 + transitions.trailing_zeros() as usize;
            transitions &= transitions - 1;
            let length = at - start;
            if length >= 5 {
                score += (length - 2) as u32;
            }
            let border = if history == 0 { size } else { 0 };
            history = push_run(history, length + border);
            if !dark {
                score += finder_penalty(history);
            }
            dark = !dark;
            start = at;
        }
    }
    let length = size - start;
    if length >= 5 {
        score += (length - 2) as u32;
    }
    if dark {
        history = push_run(history, length);
        history = push_run(history, size);
    } else {
        history = push_run(history, length + size + if history == 0 { size } else { 0 });
    }
    score + finder_penalty(history)
}
#[inline]
fn right_shift(line: Line) -> Line {
    [
        (line[0] >> 1) | (line[1] << 63),
        (line[1] >> 1) | (line[2] << 63),
        line[2] >> 1,
    ]
}
fn penalty(grid: &Grid, size: usize, valid: Line) -> u32 {
    let mut result = 0;
    let mut dark = 0;
    let valid_pair = line_mask(size - 1);
    let mut prev = [0; 3];
    for (i, &row) in grid.rows.iter().enumerate() {
        result += line_penalty(row, size, valid);
        result += line_penalty(grid.cols[i], size, valid);
        dark += row.iter().map(|x| x.count_ones()).sum::<u32>();
        if i != 0 {
            let equal = std::array::from_fn(|j| !(row[j] ^ prev[j]));
            let eq_next = right_shift(equal);
            let next = right_shift(row);
            for j in 0..3 {
                result +=
                    3 * (equal[j] & eq_next[j] & !(row[j] ^ next[j]) & valid_pair[j]).count_ones();
            }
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
            set_bit(&mut packed, i, dark);
        }
        assert_eq!(
            line_penalty(packed, line.len(), line_mask(line.len())),
            scalar_line_penalty(line)
        );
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
}
