//! Lua 5.1 byte patterns with compact instructions and explicit backtracking.
use crate::memory::{Buffer, Memory};
use crate::{Error, locale::add_class_bits};

mod cache;
pub(crate) use cache::Cache;
#[cfg(test)]
mod allocation_tests;

const UNFINISHED: usize = usize::MAX;
const POSITION: usize = usize::MAX - 1;
const UNUSED: usize = usize::MAX - 2;

#[derive(Clone, Copy, Debug)]
pub(crate) struct Capture {
    pub start: usize,
    pub end: usize,
}
impl Capture {
    pub fn position(self) -> bool {
        self.end == POSITION
    }
    pub fn range(self) -> Result<std::ops::Range<usize>, Error> {
        if self.end >= UNUSED {
            return Err(error("unfinished capture"));
        }
        Ok(self.start..self.end)
    }
}
const EMPTY: Capture = Capture {
    start: 0,
    end: UNUSED,
};

#[derive(Clone, Copy, Debug)]
pub(crate) struct Matched {
    pub start: usize,
    pub end: usize,
    pub captures: [Capture; 32],
    pub count: u8,
}
impl Matched {
    pub fn capture(&self, index: usize) -> Result<Capture, Error> {
        MatchSpan {
            start: self.start,
            end: self.end,
            count: self.count,
        }
        .capture(&self.captures, index)
    }
}

#[derive(Clone, Copy)]
pub(crate) struct MatchSpan {
    pub start: usize,
    pub end: usize,
    count: u8,
}

impl MatchSpan {
    fn capture(self, captures: &[Capture; 32], index: usize) -> Result<Capture, Error> {
        if self.count == 0 && index == 0 {
            return Ok(Capture {
                start: self.start,
                end: self.end,
            });
        }
        if index >= usize::from(self.count) {
            return Err(error("invalid capture index"));
        }
        let c = captures[index];
        if c.end == UNFINISHED {
            return Err(error("unfinished capture"));
        }
        Ok(c)
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[repr(u8)]
enum Kind {
    Byte,
    Any,
    Set,
    Open,
    Close,
    Position,
    Balance,
    Frontier,
    Reference,
    End,
    Error,
    Literal,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[repr(u8)]
enum Repeat {
    One,
    Optional,
    Star,
    Plus,
    DisjointStar,
    DisjointPlus,
    Minimal,
    EndStar,
    EndPlus,
    EndDisjointStar,
    EndDisjointPlus,
    EndMinimal,
}
#[derive(Clone, Copy, Debug)]
#[repr(C)]
struct Instruction {
    kind: Kind,
    repeat: Repeat,
    // Literal width, or an end-anchored repeat's suffix bounds. The low
    // byte holds the minimum and the high byte holds the maximum.
    width: u16,
    arg: u32,
}
#[derive(Debug)]
pub(crate) struct Pattern {
    code: Buffer<Instruction>,
    sets: Buffer<[u64; 4]>,
    pub anchored: bool,
}

#[derive(Clone, Copy)]
pub(crate) enum LeadingByte<'a> {
    Literal(u8),
    Class(&'a [u64; 4]),
}

impl LeadingByte<'_> {
    pub(crate) fn find_in(self, bytes: &[u8]) -> Option<usize> {
        match self {
            Self::Literal(byte) => find_byte(bytes, byte),
            Self::Class(set) => {
                let end = class_run::<true>(bytes, set);
                (end < bytes.len()).then_some(end)
            }
        }
    }
}

impl Pattern {
    pub fn heap_bytes(&self) -> usize {
        self.code.capacity() * std::mem::size_of::<Instruction>()
            + self.sets.capacity() * std::mem::size_of::<[u64; 4]>()
    }
}

#[derive(Clone, Copy, Debug)]
enum Alternative {
    Once,
    Shorter(usize),
    Longer(usize),
    LongerBounded(usize),
}
#[derive(Clone, Copy, Debug)]
struct Choice {
    pc: usize,
    pos: usize,
    undo: usize,
    count: u8,
    alternative: Alternative,
}

#[derive(Debug)]
pub(crate) struct Work {
    choices: Buffer<Choice>,
    captures: [Capture; 32],
    undo: [(u8, Capture); 64],
    undo_len: usize,
    count: u8,
}
impl Default for Work {
    fn default() -> Self {
        Self::new_in(Memory::default())
    }
}
impl Work {
    pub(crate) fn capture(&self, span: MatchSpan, index: usize) -> Result<Capture, Error> {
        span.capture(&self.captures, index)
    }

    pub(crate) fn materialize(&self, span: MatchSpan) -> Matched {
        Matched {
            start: span.start,
            end: span.end,
            count: span.count,
            captures: self.captures,
        }
    }

    pub(crate) fn new_in(memory: Memory) -> Self {
        Self {
            choices: Buffer::new_in(memory),
            captures: [EMPTY; 32],
            undo: [(0, EMPTY); 64],
            undo_len: 0,
            count: 0,
        }
    }
}
impl Work {
    pub fn heap_bytes(&self) -> usize {
        self.choices.capacity() * std::mem::size_of::<Choice>()
    }
    fn push_choice(&mut self, choice: Choice) -> Result<(), Error> {
        self.choices.try_reserve(1).map_err(|_| Error::memory())?;
        self.choices.push(choice);
        Ok(())
    }
}
fn error(message: &'static str) -> Error {
    Error::runtime_static(message)
}

fn set_has(set: &[u64; 4], byte: u8) -> bool {
    set[usize::from(byte) / 64] & (1u64 << (byte % 64)) != 0
}

pub(crate) fn scan_boundary(bytes: &[u8], boundary: impl Fn(u8) -> bool) -> usize {
    let (chunks, tail) = bytes.as_chunks::<32>();
    for (index, chunk) in chunks.iter().enumerate() {
        // A non-short-circuiting reduction lets LLVM compare a block in parallel.
        if chunk.iter().fold(false, |hit, &byte| hit | boundary(byte)) {
            return index * 32
                + chunk
                    .iter()
                    .position(|&byte| boundary(byte))
                    .expect("delimiter in marked chunk");
        }
    }
    bytes.len() - tail.len()
        + tail
            .iter()
            .position(|&byte| boundary(byte))
            .unwrap_or(tail.len())
}

/// First matching byte from a small fixed delimiter set. Return the
/// matching lane directly instead of rescanning a vectorized block.
#[cfg(all(
    any(target_arch = "x86", target_arch = "x86_64"),
    target_feature = "avx2"
))]
#[allow(unsafe_code)]
#[inline(never)]
pub(crate) fn scan_delimiters<const N: usize>(bytes: &[u8], needles: [u8; N]) -> usize {
    #[cfg(target_arch = "x86")]
    use std::arch::x86 as arch;
    #[cfg(target_arch = "x86_64")]
    use std::arch::x86_64 as arch;
    let (blocks, tail) = bytes.as_chunks::<32>();
    // SAFETY: the compilation target enables AVX2; each unaligned load
    // reads one complete block. The fixed-size delimiter array is public.
    unsafe {
        let needles = needles.map(|b| arch::_mm256_set1_epi8(b as i8));
        for (index, block) in blocks.iter().enumerate() {
            let lanes = arch::_mm256_loadu_si256(block.as_ptr().cast());
            let mut matches = arch::_mm256_setzero_si256();
            for needle in needles {
                matches = arch::_mm256_or_si256(matches, arch::_mm256_cmpeq_epi8(lanes, needle));
            }
            let hits = arch::_mm256_movemask_epi8(matches) as u32;
            if hits != 0 {
                return index * 32 + hits.trailing_zeros() as usize;
            }
        }
    }
    bytes.len() - tail.len()
        + tail
            .iter()
            .position(|b| needles.contains(b))
            .unwrap_or(tail.len())
}

#[cfg(all(
    any(target_arch = "x86", target_arch = "x86_64"),
    target_feature = "sse2",
    not(target_feature = "avx2")
))]
#[allow(unsafe_code)]
#[inline(never)]
pub(crate) fn scan_delimiters<const N: usize>(bytes: &[u8], needles: [u8; N]) -> usize {
    #[cfg(target_arch = "x86")]
    use std::arch::x86 as arch;
    #[cfg(target_arch = "x86_64")]
    use std::arch::x86_64 as arch;
    let (blocks, tail) = bytes.as_chunks::<16>();
    // SAFETY: the target enables SSE2 and every unaligned load is contained
    // in one complete 16-byte block.
    unsafe {
        let needles = needles.map(|b| arch::_mm_set1_epi8(b as i8));
        for (index, block) in blocks.iter().enumerate() {
            let lanes = arch::_mm_loadu_si128(block.as_ptr().cast());
            let mut matches = arch::_mm_setzero_si128();
            for needle in needles {
                matches = arch::_mm_or_si128(matches, arch::_mm_cmpeq_epi8(lanes, needle));
            }
            let hits = arch::_mm_movemask_epi8(matches) as u32;
            if hits != 0 {
                return index * 16 + hits.trailing_zeros() as usize;
            }
        }
    }
    bytes.len() - tail.len()
        + tail
            .iter()
            .position(|b| needles.contains(b))
            .unwrap_or(tail.len())
}

#[cfg(not(all(
    any(target_arch = "x86", target_arch = "x86_64"),
    any(target_feature = "avx2", target_feature = "sse2")
)))]
#[inline]
pub(crate) fn scan_delimiters<const N: usize>(bytes: &[u8], needles: [u8; N]) -> usize {
    scan_boundary(bytes, |byte| needles.contains(&byte))
}

/// Whether string.find should interpret the needle as a Lua pattern.
pub(crate) fn has_magic(bytes: &[u8]) -> bool {
    let special = |byte| {
        matches!(
            byte,
            0 | b'^' | b'$' | b'*' | b'+' | b'?' | b'.' | b'(' | b'[' | b'%' | b'-'
        )
    };
    let rest = if bytes.len() >= 128 {
        let (prefix, tail) = bytes.split_at(8);
        if let Some(&byte) = prefix.iter().find(|&&byte| special(byte)) {
            return byte != 0;
        }
        // The ranges also flag some ordinary punctuation. Verify from the
        // first potential byte so a preceding NUL still selects plain search.
        let start = scan_boundary(tail, |byte| {
            (byte == 0)
                | (byte == b'?')
                | (byte.wrapping_sub(b'$') <= b'.' - b'$')
                | (byte.wrapping_sub(b'[') <= b'^' - b'[')
        });
        &tail[start..]
    } else {
        bytes
    };
    rest.iter()
        .find(|&&byte| special(byte))
        .is_some_and(|&byte| byte != 0)
}

const ASCII_SPACE_BITS: u64 = crate::locale::ascii_class_bits(b's')[0];

#[inline(never)]
fn class_run<const INVERT: bool>(bytes: &[u8], set: &[u64; 4]) -> usize {
    let stop = |&byte: &u8| set_has(set, byte) == INVERT;
    let Some((head, tail)) = bytes.split_first_chunk::<4>() else {
        return bytes.iter().position(stop).unwrap_or(bytes.len());
    };
    // Short matches and separators are common even in long subjects.
    // Inspect them before classifying the bitmap for the wider scanner.
    if let Some(end) = head.iter().position(stop) {
        return end;
    }
    if tail.len() >= 64 {
        let end = if INVERT {
            range_set_run(tail, &set.map(|word| !word))
        } else {
            range_set_run(tail, set)
        };
        if let Some(end) = end {
            return head.len() + end;
        }
    }
    head.len() + tail.iter().position(stop).unwrap_or(tail.len())
}

fn range_set_run(bytes: &[u8], set: &[u64; 4]) -> Option<usize> {
    if bytes.first().is_some_and(|&byte| !set_has(set, byte)) {
        return Some(0);
    }
    let mut words = set
        .iter()
        .copied()
        .enumerate()
        .filter(|&(_, bits)| bits != 0);
    let (index, bits) = words.next()?;
    if words.next().is_some() {
        let [ascii_low, ascii_high] = const { crate::locale::ascii_class_bits(b'w') };
        if *set == [ascii_low, ascii_high, 0, 0] {
            return Some(scan_boundary(bytes, |byte| !byte.is_ascii_alphanumeric()));
        }
        if *set == [!ascii_low, !ascii_high, u64::MAX, u64::MAX] {
            return Some(ascii_word_boundary(bytes));
        }
        let [hex_low, hex_high] = const { crate::locale::ascii_class_bits(b'x') };
        let hex_digit =
            |byte: u8| (byte.wrapping_sub(b'0') <= 9) | ((byte | 0x20).wrapping_sub(b'a') <= 5);
        if *set == [hex_low, hex_high, 0, 0] {
            return Some(scan_boundary(bytes, |byte| !hex_digit(byte)));
        }
        if *set == [!hex_low, !hex_high, u64::MAX, u64::MAX] {
            return Some(scan_boundary(bytes, hex_digit));
        }
        return excluded_set_run(bytes, set);
    }
    if index == 0 && bits == ASCII_SPACE_BITS {
        return Some(scan_boundary(bytes, |byte| {
            !crate::locale::ascii_space(byte)
        }));
    }
    let offset = bits.trailing_zeros();
    let normalized = bits >> offset;
    let first = (index * 64) as u8 + offset as u8;
    if normalized & normalized.wrapping_add(1) != 0 {
        // Identical contiguous halves differ only in bit 5, as in [A-Za-z].
        let half = normalized as u32;
        if normalized >> 32 == u64::from(half) && half & half.wrapping_add(1) == 0 {
            let width = half.ilog2() as u8;
            return Some(scan_boundary(bytes, |byte| {
                (byte & !0x20).wrapping_sub(first) > width
            }));
        }
        return None;
    }
    let width = normalized.ilog2() as u8;
    Some(if width == 0 {
        byte_run(bytes, first)
    } else {
        scan_boundary(bytes, |byte| byte.wrapping_sub(first) > width)
    })
}

pub(crate) fn ascii_alphanumeric_lanes(word: u64) -> u64 {
    const LANES: u64 = 0x0101_0101_0101_0101;
    const HIGH: u64 = LANES * 0x80;
    // Setting high bits prevents borrows between byte lanes.
    let padded = word | HIGH;
    let lower = padded | (LANES * 0x20);
    let digits = padded.wrapping_sub(LANES * u64::from(b'0'))
        & !padded.wrapping_sub(LANES * u64::from(b'9' + 1));
    let letters = lower.wrapping_sub(LANES * u64::from(b'a'))
        & !lower.wrapping_sub(LANES * u64::from(b'z' + 1));
    (digits | letters) & !word & HIGH
}

fn ascii_word_boundary(bytes: &[u8]) -> usize {
    let (words, tail) = bytes.as_chunks::<8>();
    for (index, &word) in words.iter().enumerate() {
        let hits = ascii_alphanumeric_lanes(u64::from_le_bytes(word));
        if hits != 0 {
            return index * 8 + (hits.trailing_zeros() / 8) as usize;
        }
    }
    bytes.len() - tail.len()
        + tail
            .iter()
            .position(u8::is_ascii_alphanumeric)
            .unwrap_or(tail.len())
}

#[inline(never)]
fn excluded_set_run(bytes: &[u8], set: &[u64; 4]) -> Option<usize> {
    let mut holes = set
        .iter()
        .copied()
        .enumerate()
        .filter(|&(_, bits)| bits != u64::MAX);
    let Some((index, bits)) = holes.next() else {
        return Some(bytes.len());
    };
    if holes.next().is_some() {
        return None;
    }
    let missing = !bits;
    if index == 0 && missing == ASCII_SPACE_BITS {
        return Some(scan_boundary(bytes, crate::locale::ascii_space));
    }
    let base = (index * 64) as u8;
    let offset = missing.trailing_zeros();
    let first = base + offset as u8;
    match missing & (missing - 1) {
        0 => Some(find_byte(bytes, first).unwrap_or(bytes.len())),
        second if second.is_power_of_two() => {
            let second = base + second.trailing_zeros() as u8;
            Some(scan_boundary(bytes, |byte| {
                (byte == first) | (byte == second)
            }))
        }
        _ => {
            let run = missing >> offset;
            if run & run.wrapping_add(1) != 0 {
                return None;
            }
            let width = run.ilog2() as u8;
            Some(scan_boundary(bytes, |byte| {
                byte.wrapping_sub(first) <= width
            }))
        }
    }
}

pub(crate) fn find_byte(bytes: &[u8], byte: u8) -> Option<usize> {
    if bytes.len() < 16 {
        return bytes.iter().position(|&candidate| candidate == byte);
    }
    if bytes[0] == byte {
        return Some(0);
    }
    if bytes.len() >= 32 {
        return find_byte_in_blocks(bytes, byte);
    }
    let needle = u64::from_le_bytes([byte; 8]);
    let (words, tail) = bytes.as_chunks::<8>();
    for (index, &word) in words.iter().enumerate() {
        let xor = u64::from_le_bytes(word) ^ needle;
        let hits = xor.wrapping_sub(0x0101_0101_0101_0101) & !xor & 0x8080_8080_8080_8080;
        if hits != 0 {
            // Borrows can flag a later lane. The least significant hit is exact.
            return Some(index * 8 + (hits.trailing_zeros() / 8) as usize);
        }
    }
    tail.iter()
        .position(|&candidate| candidate == byte)
        .map(|index| words.len() * 8 + index)
}

// Return the first matching lane from the same vector comparison that
// detected the byte. Do not rescan a matching 32-byte block or expand its
// lane mask into a scalar decision tree.
#[cfg(all(
    any(target_arch = "x86", target_arch = "x86_64"),
    target_feature = "avx2"
))]
#[allow(unsafe_code)]
#[inline(never)]
pub(crate) fn find_byte_in_blocks(bytes: &[u8], byte: u8) -> Option<usize> {
    #[cfg(target_arch = "x86")]
    use std::arch::x86 as arch;
    #[cfg(target_arch = "x86_64")]
    use std::arch::x86_64 as arch;
    let (blocks, tail) = bytes.as_chunks::<32>();
    // SAFETY: AVX2 is enabled for this compilation target. Each load reads
    // exactly one complete 32-byte block using an unaligned load.
    unsafe {
        let needle = arch::_mm256_set1_epi8(byte as i8);
        for (index, block) in blocks.iter().enumerate() {
            let lanes = arch::_mm256_loadu_si256(block.as_ptr().cast());
            let hits = arch::_mm256_movemask_epi8(arch::_mm256_cmpeq_epi8(lanes, needle)) as u32;
            if hits != 0 {
                return Some(index * 32 + hits.trailing_zeros() as usize);
            }
        }
    }
    tail.iter()
        .position(|&candidate| candidate == byte)
        .map(|offset| bytes.len() - tail.len() + offset)
}

#[cfg(all(
    any(target_arch = "x86", target_arch = "x86_64"),
    target_feature = "sse2",
    not(target_feature = "avx2")
))]
#[allow(unsafe_code)]
#[inline(never)]
pub(crate) fn find_byte_in_blocks(bytes: &[u8], byte: u8) -> Option<usize> {
    #[cfg(target_arch = "x86")]
    use std::arch::x86 as arch;
    #[cfg(target_arch = "x86_64")]
    use std::arch::x86_64 as arch;
    let (blocks, tail) = bytes.as_chunks::<32>();
    // SAFETY: SSE2 is enabled for this target; both unaligned loads stay
    // within the one complete block, including its last byte.
    unsafe {
        let needle = arch::_mm_set1_epi8(byte as i8);
        for (index, block) in blocks.iter().enumerate() {
            let low = arch::_mm_loadu_si128(block.as_ptr().cast());
            let high = arch::_mm_loadu_si128(block.as_ptr().add(16).cast());
            let low = arch::_mm_movemask_epi8(arch::_mm_cmpeq_epi8(low, needle)) as u32;
            let high = arch::_mm_movemask_epi8(arch::_mm_cmpeq_epi8(high, needle)) as u32;
            let hits = low | (high << 16);
            if hits != 0 {
                return Some(index * 32 + hits.trailing_zeros() as usize);
            }
        }
    }
    tail.iter()
        .position(|&candidate| candidate == byte)
        .map(|offset| bytes.len() - tail.len() + offset)
}

#[cfg(not(all(
    any(target_arch = "x86", target_arch = "x86_64"),
    any(target_feature = "avx2", target_feature = "sse2")
)))]
#[inline(never)]
pub(crate) fn find_byte_in_blocks(bytes: &[u8], byte: u8) -> Option<usize> {
    let (blocks, tail) = bytes.as_chunks::<32>();
    for (index, block) in blocks.iter().enumerate() {
        // Reduce the whole block so LLVM can compare its bytes in parallel.
        if block
            .iter()
            .fold(false, |hit, &candidate| hit | (candidate == byte))
        {
            return block
                .iter()
                .position(|&candidate| candidate == byte)
                .map(|offset| index * 32 + offset);
        }
    }
    tail.iter()
        .position(|&candidate| candidate == byte)
        .map(|offset| bytes.len() - tail.len() + offset)
}

#[inline(never)]
fn rfind_byte(bytes: &[u8], byte: u8) -> Option<usize> {
    let (head, blocks) = bytes.as_rchunks::<32>();
    for (index, block) in blocks.iter().enumerate().rev() {
        if block
            .iter()
            .fold(false, |hit, &candidate| hit | (candidate == byte))
        {
            return block
                .iter()
                .rposition(|&candidate| candidate == byte)
                .map(|offset| head.len() + index * 32 + offset);
        }
    }
    head.iter().rposition(|&candidate| candidate == byte)
}

#[inline(never)]
pub(crate) fn find_dense_literal(bytes: &[u8], needle: &[u8], anchor: usize) -> Option<usize> {
    let count = bytes.len().checked_sub(needle.len())? + 1;
    let middle = (needle.len() - usize::from(anchor != 0)) / 2;
    let (left, left_tail) = bytes[anchor..anchor + count].as_chunks::<32>();
    let (right, right_tail) = bytes[middle..middle + count].as_chunks::<32>();
    let (first, second) = (needle[anchor], needle[middle]);
    let matches = |(&a, &b): (&u8, &u8)| (a == first) & (b == second);
    let first_word = u64::from_le_bytes([first; 8]);
    let second_word = u64::from_le_bytes([second; 8]);
    const LOW_BITS: u64 = 0x7f7f_7f7f_7f7f_7f7f;
    const HIGH_BITS: u64 = !LOW_BITS;
    for (index, (a, b)) in left.iter().zip(right).enumerate() {
        // Check both bytes in parallel before comparing any full windows.
        if !a.iter().zip(b).fold(false, |hit, pair| hit | matches(pair)) {
            continue;
        }
        for (word, (&a, &b)) in a
            .as_chunks::<8>()
            .0
            .iter()
            .zip(b.as_chunks::<8>().0)
            .enumerate()
        {
            let different =
                (u64::from_le_bytes(a) ^ first_word) | (u64::from_le_bytes(b) ^ second_word);
            // Set the high bit of each lane where both probe bytes matched.
            let mut hits = !(different | ((different & LOW_BITS) + LOW_BITS)) & HIGH_BITS;
            while hits != 0 {
                let start = index * 32 + word * 8 + (hits.trailing_zeros() / 8) as usize;
                if bytes[start..].starts_with(needle) {
                    return Some(start);
                }
                hits &= hits - 1;
            }
        }
    }
    let start = left.len() * 32;
    left_tail
        .iter()
        .zip(right_tail)
        .zip(bytes[start..].windows(needle.len()))
        .position(|(pair, window)| matches(pair) && window == needle)
        .map(|offset| start + offset)
}

pub(crate) fn byte_run(bytes: &[u8], byte: u8) -> usize {
    let (blocks, tail) = bytes.as_chunks::<32>();
    let block = [byte; 32];
    let (prefix, rest) = match blocks.iter().position(|bytes| *bytes != block) {
        Some(index) => (index * 32, blocks[index].as_slice()),
        None => (bytes.len() - tail.len(), tail),
    };
    let expected = u64::from_le_bytes([byte; 8]);
    let (words, tail) = rest.as_chunks::<8>();
    for (index, &word) in words.iter().enumerate() {
        let different = u64::from_le_bytes(word) ^ expected;
        if different != 0 {
            return prefix + index * 8 + (different.trailing_zeros() / 8) as usize;
        }
    }
    prefix
        + words.len() * 8
        + tail
            .iter()
            .position(|&candidate| candidate != byte)
            .unwrap_or(tail.len())
}

fn balance_end(source: &[u8], pos: usize, left: u8, right: u8) -> Option<usize> {
    let rest = source.get(pos..)?.strip_prefix(&[left])?;
    // The closing byte takes precedence, so equal delimiters cannot nest.
    if left == right {
        return find_byte(rest, right).map(|offset| pos + 2 + offset);
    }
    let (blocks, tail) = rest.as_chunks::<32>();
    let scan = |bytes: &[u8], depth: &mut usize| {
        for (index, &byte) in bytes.iter().enumerate() {
            if byte == right {
                *depth -= 1;
                if *depth == 0 {
                    return Some(index);
                }
            } else if byte == left {
                *depth += 1;
            }
        }
        None
    };
    let mut depth = 1usize;
    for (index, block) in blocks.iter().enumerate() {
        let (opens, closes) = block.iter().fold((0u8, 0u8), |(opens, closes), &byte| {
            (
                opens + u8::from(byte == left),
                closes + u8::from(byte == right),
            )
        });
        // Only inspect order when the closing delimiters could exhaust depth.
        if usize::from(closes) < depth {
            depth += usize::from(opens);
            depth -= usize::from(closes);
        } else if let Some(offset) = scan(block, &mut depth) {
            return Some(pos + 2 + index * 32 + offset);
        }
    }
    scan(tail, &mut depth).map(|offset| source.len() - tail.len() + offset + 1)
}

// Bracket syntax is parsed into a bitmap; errors remain deferred instructions.
fn bracket(pattern: &[u8], start: usize) -> Option<(usize, [u64; 4])> {
    let mut first = start + 1;
    let negate = pattern.get(first) == Some(&b'^');
    first += usize::from(negate);
    let mut end = first;
    loop {
        if end >= pattern.len() {
            return None;
        }
        if pattern[end] == b'%' && end + 1 < pattern.len() {
            end += 1;
        }
        end += 1;
        if pattern.get(end) == Some(&b']') {
            break;
        }
    }
    let mut set = [0u64; 4];
    let mut members = &pattern[first..end];
    while let [start, rest @ ..] = members {
        if let [b'%', code, rest @ ..] = members {
            add_class_bits(&mut set, *code);
            members = rest;
            continue;
        }
        if let [b'-', last, rest @ ..] = rest {
            members = rest;
            if start <= last {
                let first_word = usize::from(*start / 64);
                let last_word = usize::from(*last / 64);
                let head = u64::MAX << (*start % 64);
                let tail = u64::MAX >> (63 - *last % 64);
                if first_word == last_word {
                    set[first_word] |= head & tail;
                } else {
                    set[first_word] |= head;
                    set[first_word + 1..last_word].fill(u64::MAX);
                    set[last_word] |= tail;
                }
            }
        } else {
            members = rest;
            set[usize::from(*start / 64)] |= 1u64 << (*start % 64);
        }
    }
    if negate {
        set = set.map(|word| !word);
    }
    Some((end + 1, set))
}

fn prune_disjoint_repeats(code: &mut [Instruction], sets: &[[u64; 4]]) {
    let mut next: Option<Instruction> = None;
    for instruction in code.iter_mut().rev() {
        if matches!(instruction.kind, Kind::Open | Kind::Close | Kind::Position) {
            continue;
        }
        if matches!(instruction.repeat, Repeat::Star | Repeat::Plus)
            && let Some(following) = next
            && following.repeat == Repeat::One
        {
            let disjoint = match (instruction.kind, following.kind) {
                (Kind::Byte, Kind::Byte | Kind::Literal) => {
                    instruction.arg as u8 != following.arg as u8
                }
                (Kind::Set, Kind::Byte | Kind::Literal) => {
                    !set_has(&sets[instruction.arg as usize], following.arg as u8)
                }
                (Kind::Byte, Kind::Set) => {
                    !set_has(&sets[following.arg as usize], instruction.arg as u8)
                }
                (Kind::Set, Kind::Set) => sets[instruction.arg as usize]
                    .iter()
                    .zip(sets[following.arg as usize])
                    .all(|(left, right)| left & right == 0),
                _ => false,
            };
            // Shortening this run would put one of its own bytes at the
            // required next atom, which rejects every byte in the run.
            if disjoint {
                instruction.repeat = if instruction.repeat == Repeat::Plus {
                    Repeat::DisjointPlus
                } else {
                    Repeat::DisjointStar
                };
            }
        }
        next = Some(*instruction);
    }
}

fn bound_end_repeat(code: &mut [Instruction]) {
    let Some((end, suffix)) = code.split_last_mut() else {
        return;
    };
    if end.kind != Kind::End {
        return;
    }
    let (mut min, mut max) = (0, 0);
    for i in suffix.iter_mut().rev() {
        match (i.kind, i.repeat) {
            (Kind::Open | Kind::Close | Kind::Position | Kind::Frontier, _) => {}
            (Kind::Literal, _) => {
                min += i.width;
                max += i.width;
            }
            (Kind::Byte | Kind::Any | Kind::Set, Repeat::One) => {
                min += 1;
                max += 1;
            }
            (Kind::Byte | Kind::Any | Kind::Set, Repeat::Optional) => max += 1,
            (Kind::Byte | Kind::Any | Kind::Set, _) => {
                // Ending outside this window fails the suffix. Keep the
                // existing greedy or minimal order within the window.
                i.repeat = match i.repeat {
                    Repeat::Star => Repeat::EndStar,
                    Repeat::Plus => Repeat::EndPlus,
                    Repeat::DisjointStar => Repeat::EndDisjointStar,
                    Repeat::DisjointPlus => Repeat::EndDisjointPlus,
                    Repeat::Minimal => Repeat::EndMinimal,
                    _ => unreachable!("unbounded repeat"),
                };
                i.width = min | (max << 8);
                return;
            }
            // A reference or deferred error may raise before the end check.
            _ => return,
        }
        if max > u16::from(u8::MAX) {
            return;
        }
    }
}

impl Pattern {
    pub fn compile(pattern: &[u8], anchor: bool, memory: Memory) -> Result<Self, Error> {
        // Lua 5.1's pattern interpreter treats a zero byte as the pattern terminator.
        let pattern = &pattern[..find_byte(pattern, 0).unwrap_or(pattern.len())];
        let anchored = anchor && pattern.first() == Some(&b'^');
        let mut p = usize::from(anchored);
        let mut code = Buffer::<Instruction>::new_in(memory.clone());
        code.try_reserve_exact(pattern.len())
            .map_err(|_| Error::memory())?;
        let prune_repeats = memory.uses_global_allocator();
        let mut sets = Buffer::new_in(memory);
        let mut open = [0u32; 32];
        let mut open_count = 0;
        let mut captures = 0u32;
        while p < pattern.len() {
            let mut kind = Kind::Byte;
            let mut arg = u32::from(pattern[p]);
            let mut quantifiable = false;
            match pattern[p] {
                b'(' => {
                    if captures >= 32 {
                        kind = Kind::Error;
                        arg = 4;
                    } else {
                        arg = captures;
                        captures += 1;
                        if pattern.get(p + 1) == Some(&b')') {
                            kind = Kind::Position;
                            p += 1;
                        } else {
                            kind = Kind::Open;
                            open[open_count] = arg;
                            open_count += 1;
                        }
                    }
                }
                b')' => {
                    if open_count != 0 {
                        open_count -= 1;
                        kind = Kind::Close;
                        arg = open[open_count];
                    } else {
                        kind = Kind::Error;
                        arg = 5;
                    }
                }
                b'$' if p + 1 == pattern.len() => kind = Kind::End,
                b'.' => {
                    kind = Kind::Any;
                    quantifiable = true;
                }
                b'[' => {
                    if let Some((end, set)) = bracket(pattern, p) {
                        kind = Kind::Set;
                        arg = sets.len() as u32;
                        sets.try_reserve(1).map_err(|_| Error::memory())?;
                        sets.push(set);
                        p = end - 1;
                        quantifiable = true;
                    } else {
                        kind = Kind::Error;
                        arg = 1;
                    }
                }
                b'%' => {
                    p += 1;
                    match pattern.get(p).copied() {
                        None => {
                            kind = Kind::Error;
                            arg = 0;
                        }
                        Some(b'b') => {
                            if let (Some(&left), Some(&right)) =
                                (pattern.get(p + 1), pattern.get(p + 2))
                            {
                                kind = Kind::Balance;
                                arg = u32::from(left) | (u32::from(right) << 8);
                                p += 2;
                            } else {
                                kind = Kind::Error;
                                arg = 3;
                            }
                        }
                        Some(b'f') => {
                            if pattern.get(p + 1) == Some(&b'[') {
                                if let Some((end, set)) = bracket(pattern, p + 1) {
                                    kind = Kind::Frontier;
                                    arg = sets.len() as u32;
                                    sets.try_reserve(1).map_err(|_| Error::memory())?;
                                    sets.push(set);
                                    p = end - 1;
                                } else {
                                    kind = Kind::Error;
                                    arg = 1;
                                }
                            } else {
                                kind = Kind::Error;
                                arg = 2;
                            }
                        }
                        Some(c) if crate::locale::is_digit(c) => {
                            kind = Kind::Reference;
                            arg = u32::from(c - b'0');
                        }
                        Some(c) => {
                            kind = Kind::Set;
                            arg = sets.len() as u32;
                            let mut set = [0; 4];
                            add_class_bits(&mut set, c);
                            sets.try_reserve(1).map_err(|_| Error::memory())?;
                            sets.push(set);
                            quantifiable = true;
                        }
                    }
                }
                _ => quantifiable = true,
            }
            p += 1;
            let repeat = if quantifiable {
                match pattern.get(p) {
                    Some(b'?') => Repeat::Optional,
                    Some(b'*') => Repeat::Star,
                    Some(b'+') => Repeat::Plus,
                    Some(b'-') => Repeat::Minimal,
                    _ => Repeat::One,
                }
            } else {
                Repeat::One
            };
            if repeat != Repeat::One {
                p += 1;
            }
            if kind == Kind::Byte
                && repeat == Repeat::One
                && let Some(last) = code.last_mut()
                && matches!(last.kind, Kind::Byte | Kind::Literal)
                && last.repeat == Repeat::One
                && last.width < 4
            {
                // The low byte remains the leading literal for unanchored search.
                last.arg |= arg << (last.width * 8);
                last.width += 1;
                last.kind = Kind::Literal;
            } else {
                code.push(Instruction {
                    kind,
                    repeat,
                    width: 1,
                    arg,
                });
            }
            if kind == Kind::Error {
                break;
            }
        }
        if prune_repeats {
            prune_disjoint_repeats(&mut code, &sets);
        }
        bound_end_repeat(&mut code);
        Ok(Self {
            code,
            sets,
            anchored,
        })
    }
    fn atom(&self, pc: usize, byte: u8) -> bool {
        let i = self.code[pc];
        match i.kind {
            Kind::Byte => byte == i.arg as u8,
            Kind::Any => true,
            Kind::Set => set_has(&self.sets[i.arg as usize], byte),
            _ => unreachable!("repeated pattern atom"),
        }
    }
    fn repeat_run(&self, i: Instruction, bytes: &[u8]) -> usize {
        match i.kind {
            Kind::Any => bytes.len(),
            Kind::Byte => byte_run(bytes, i.arg as u8),
            Kind::Set => class_run::<false>(bytes, &self.sets[i.arg as usize]),
            _ => unreachable!("repeated pattern atom"),
        }
    }
    #[inline(never)]
    fn end_repeat(
        &self,
        i: Instruction,
        source: &[u8],
        pc: usize,
        start: usize,
        work: &mut Work,
    ) -> Result<Option<usize>, Error> {
        let min = usize::from(i.width as u8);
        let max = usize::from(i.width >> 8);
        let required = usize::from(matches!(
            i.repeat,
            Repeat::EndPlus | Repeat::EndDisjointPlus
        ));
        let first = (start + required).max(source.len().saturating_sub(max));
        let Some(last) = source.len().checked_sub(min).filter(|&last| first <= last) else {
            return Ok(None);
        };
        let shortest = i.repeat == Repeat::EndMinimal;
        let stop = if shortest { first } else { last };
        let end = start + self.repeat_run(i, &source[start..stop]);
        if end < first {
            return Ok(None);
        }
        let alternative = if shortest && end < last && self.atom(pc, source[end]) {
            Some((end + 1, Alternative::LongerBounded(last)))
        } else if matches!(i.repeat, Repeat::EndStar | Repeat::EndPlus) && end > first {
            Some((end - 1, Alternative::Shorter(first)))
        } else {
            None
        };
        if let Some((pos, alternative)) = alternative {
            work.push_choice(Choice {
                pc: pc + 1,
                pos,
                undo: work.undo_len,
                count: work.count,
                alternative,
            })?;
        }
        Ok(Some(end))
    }

    fn literal_byte(&self, pc: usize) -> Option<u8> {
        let next = self.code.get(pc)?;
        (next.repeat == Repeat::One && matches!(next.kind, Kind::Byte | Kind::Literal))
            .then_some(next.arg as u8)
    }
    /// The mandatory literal or class after any leading capture instructions.
    /// Leading captures only record positions in compiler-assigned work slots.
    pub(crate) fn leading_byte(&self) -> Option<LeadingByte<'_>> {
        let first = self.code.iter().find(|instruction| {
            !matches!(instruction.kind, Kind::Open | Kind::Close | Kind::Position)
        })?;
        if !matches!(
            first.repeat,
            Repeat::One
                | Repeat::Plus
                | Repeat::DisjointPlus
                | Repeat::EndPlus
                | Repeat::EndDisjointPlus
        ) {
            return None;
        }
        match first.kind {
            Kind::Byte | Kind::Literal | Kind::Balance => {
                Some(LeadingByte::Literal(first.arg as u8))
            }
            Kind::Set => Some(LeadingByte::Class(&self.sets[first.arg as usize])),
            _ => None,
        }
    }
    pub fn find(
        &self,
        source: &[u8],
        start: usize,
        work: &mut Work,
    ) -> Result<Option<Matched>, Error> {
        if self.anchored {
            if start > source.len() {
                return Ok(None);
            }
            return self.match_at(source, start, work);
        }
        let first = self.leading_byte();
        let mut pos = start;
        while pos <= source.len() {
            if let Some(first) = first {
                let Some(offset) = first.find_in(&source[pos..]) else {
                    return Ok(None);
                };
                pos += offset;
            }
            if let Some(found) = self.match_at(source, pos, work)? {
                return Ok(Some(found));
            }
            pos += 1;
        }
        Ok(None)
    }
    pub fn match_at(
        &self,
        source: &[u8],
        start: usize,
        work: &mut Work,
    ) -> Result<Option<Matched>, Error> {
        Ok(self
            .match_span(source, start, work)?
            .map(|span| work.materialize(span)))
    }

    pub(crate) fn match_span(
        &self,
        source: &[u8],
        start: usize,
        work: &mut Work,
    ) -> Result<Option<MatchSpan>, Error> {
        // Slots at or beyond `count` are never read, and every opened slot is
        // written before use, so earlier attempts' captures need no reset.
        work.choices.clear();
        work.undo_len = 0;
        work.count = 0;
        let mut pc = 0;
        let mut pos = start;
        'match_loop: loop {
            if pc == self.code.len() {
                return Ok(Some(MatchSpan {
                    start,
                    end: pos,
                    count: work.count,
                }));
            }
            let i = self.code[pc];
            let mut matched = true;
            match i.kind {
                Kind::Literal => {
                    let width = usize::from(i.width);
                    let bytes = i.arg.to_le_bytes();
                    matched = source.get(pos..).is_some_and(|tail| {
                        if width == 4 {
                            tail.starts_with(&bytes)
                        } else {
                            tail.starts_with(&bytes[..width])
                        }
                    });
                    if matched {
                        pos += width;
                    }
                }
                Kind::Byte | Kind::Any | Kind::Set => {
                    let one = || source.get(pos).is_some_and(|&b| self.atom(pc, b));
                    match i.repeat {
                        Repeat::One => {
                            if one() {
                                pos += 1;
                            } else {
                                matched = false;
                            }
                        }
                        Repeat::Minimal => {
                            if one() {
                                work.push_choice(Choice {
                                    pc: pc + 1,
                                    pos: pos + 1,
                                    undo: work.undo_len,
                                    count: work.count,
                                    alternative: Alternative::Longer(pc),
                                })?;
                            }
                        }
                        Repeat::Optional => {
                            if one() {
                                work.push_choice(Choice {
                                    pc: pc + 1,
                                    pos,
                                    undo: work.undo_len,
                                    count: work.count,
                                    alternative: Alternative::Once,
                                })?;
                                pos += 1;
                            }
                        }
                        Repeat::Star
                        | Repeat::Plus
                        | Repeat::DisjointStar
                        | Repeat::DisjointPlus => {
                            let rest = source.get(pos..).unwrap_or_default();
                            let run = match i.kind {
                                Kind::Any => rest.len(),
                                Kind::Byte => byte_run(rest, i.arg as u8),
                                Kind::Set => class_run::<false>(rest, &self.sets[i.arg as usize]),
                                _ => unreachable!("repeated pattern atom"),
                            };
                            let min = usize::from(matches!(
                                i.repeat,
                                Repeat::Plus | Repeat::DisjointPlus
                            ));
                            if run < min {
                                matched = false;
                            } else {
                                let start = pos;
                                pos += run;
                                if run > min && matches!(i.repeat, Repeat::Star | Repeat::Plus) {
                                    work.push_choice(Choice {
                                        pc: pc + 1,
                                        pos: pos - 1,
                                        undo: work.undo_len,
                                        count: work.count,
                                        alternative: Alternative::Shorter(start + min),
                                    })?;
                                }
                            }
                        }
                        Repeat::EndStar
                        | Repeat::EndPlus
                        | Repeat::EndDisjointStar
                        | Repeat::EndDisjointPlus
                        | Repeat::EndMinimal => {
                            if let Some(end) = self.end_repeat(i, source, pc, pos, work)? {
                                pos = end;
                            } else {
                                matched = false;
                            }
                        }
                    }
                }
                Kind::Open | Kind::Position | Kind::Close => {
                    let slot = i.arg as usize;
                    if i.kind == Kind::Close && work.captures[slot].end != UNFINISHED {
                        return Err(error("invalid pattern capture"));
                    }
                    if !work.choices.is_empty() {
                        work.undo[work.undo_len] = (slot as u8, work.captures[slot]);
                        work.undo_len += 1;
                    }
                    if i.kind == Kind::Close {
                        work.captures[slot].end = pos;
                    } else {
                        work.captures[slot] = Capture {
                            start: pos,
                            end: if i.kind == Kind::Open {
                                UNFINISHED
                            } else {
                                POSITION
                            },
                        };
                        work.count = work.count.max(slot as u8 + 1);
                    }
                }
                Kind::Balance => {
                    let left = i.arg as u8;
                    let right = (i.arg >> 8) as u8;
                    if let Some(end) = balance_end(source, pos, left, right) {
                        pos = end;
                    } else {
                        matched = false;
                    }
                }
                Kind::Frontier => {
                    let set = &self.sets[i.arg as usize];
                    let previous = if pos == 0 { 0 } else { source[pos - 1] };
                    let next = source.get(pos).copied().unwrap_or(0);
                    matched = !set_has(set, previous) && set_has(set, next);
                }
                Kind::Reference => {
                    let slot = i.arg.wrapping_sub(1) as usize;
                    if slot >= usize::from(work.count) || work.captures[slot].end == UNFINISHED {
                        return Err(error("invalid capture index"));
                    }
                    let capture = work.captures[slot];
                    if capture.position() {
                        matched = false;
                    } else {
                        let bytes = &source[capture.start..capture.end];
                        if source.get(pos..pos + bytes.len()) == Some(bytes) {
                            pos += bytes.len();
                        } else {
                            matched = false;
                        }
                    }
                }
                Kind::End => matched = pos == source.len(),
                Kind::Error => {
                    return Err(error(match i.arg {
                        0 => "malformed pattern (ends with '%')",
                        1 => "malformed pattern (missing ']')",
                        2 => "missing '[' after '%f' in pattern",
                        3 => "unbalanced pattern",
                        4 => "too many captures",
                        _ => "invalid pattern capture",
                    }));
                }
            }
            if matched {
                pc += 1;
                continue;
            }
            if let Some(mut choice) = work.choices.pop() {
                while work.undo_len > choice.undo {
                    work.undo_len -= 1;
                    let (slot, old) = work.undo[work.undo_len];
                    work.captures[usize::from(slot)] = old;
                }
                work.count = choice.count;
                pc = choice.pc;
                pos = choice.pos;
                match choice.alternative {
                    Alternative::Once => {}
                    Alternative::Shorter(min) => {
                        if pos - min >= 64
                            && let Some(needle) = self.literal_byte(pc)
                            && source[pos] != needle
                        {
                            // All shorter lengths are valid for the repetition.
                            // The next literal decides which ones can match.
                            pos = min + rfind_byte(&source[min..pos], needle).unwrap_or(0);
                        }
                        if pos > min {
                            choice.pos = pos - 1;
                            work.choices.push(choice);
                        }
                    }
                    Alternative::Longer(atom) => {
                        let tail = &source[pos..];
                        if tail.len() >= 64
                            && self.code[atom].kind == Kind::Any
                            && let Some(needle) = self.literal_byte(pc)
                        {
                            // The mandatory literal rejects every skipped position
                            // before any capture or deferred error can be reached.
                            pos += find_byte(tail, needle).unwrap_or(tail.len());
                        }
                        if source.get(pos).is_some_and(|&b| self.atom(atom, b)) {
                            choice.pos = pos + 1;
                            work.choices.push(choice);
                        }
                    }
                    Alternative::LongerBounded(last) => {
                        if pos < last && source.get(pos).is_some_and(|&b| self.atom(pc - 1, b)) {
                            choice.pos = pos + 1;
                            work.choices.push(choice);
                        }
                    }
                }
                continue 'match_loop;
            }
            return Ok(None);
        }
    }
}

#[cfg(test)]
mod byte_search_tests {
    use super::{
        Memory, Pattern, Work, balance_end, byte_run, class_run, find_byte, find_dense_literal,
        has_magic, range_set_run, set_has,
    };

    #[test]
    fn disjoint_runs_keep_captures_with_and_without_earlier_backtracking() {
        let mut work = Work::default();
        let pattern = Pattern::compile(b"^(%d+):(%u%u)$", true, Memory::default()).unwrap();
        let found = pattern.find(b"12:AB", 0, &mut work).unwrap().unwrap();
        assert_eq!(found.capture(0).unwrap().range().unwrap(), 0..2);
        assert_eq!(found.capture(1).unwrap().range().unwrap(), 3..5);
        assert!(work.choices.is_empty());
        assert_eq!(work.choices.capacity(), 0);
        assert!(pattern.find(b"12:Ab", 0, &mut work).unwrap().is_none());

        let pattern = Pattern::compile(b"^.*#(%d+):(%u%u).*$", true, Memory::default()).unwrap();
        let found = pattern.find(b"#12:AB#3:Ax", 0, &mut work).unwrap().unwrap();
        assert_eq!(found.capture(0).unwrap().range().unwrap(), 1..3);
        assert_eq!(found.capture(1).unwrap().range().unwrap(), 4..6);
    }

    #[test]
    fn magic_scan_keeps_the_first_special_byte_across_blocks() {
        for index in [0, 7, 8, 31, 32, 39, 40, 63, 64, 127, 128, 159] {
            let mut bytes = [b'x'; 161];
            for byte in 0..=u8::MAX {
                bytes[index] = byte;
                bytes[160] = b'x';
                assert_eq!(has_magic(&bytes), b"^$*+?.([%-".contains(&byte));
                bytes[160] = b'$';
                assert_eq!(has_magic(&bytes), byte != 0);
            }
        }
    }

    #[test]
    fn packed_literals_preserve_backtracking_and_deferred_errors() {
        let mut work = Work::default();
        let memory = Memory::default();
        let pattern = Pattern::compile(b"^.*(abcd\xff)z?END$", true, memory.clone()).unwrap();
        let source = b"headabcd\xffzEND";
        let found = pattern.find(source, 0, &mut work).unwrap().unwrap();
        assert_eq!((found.start, found.end), (0, source.len()));
        assert_eq!(found.capture(0).unwrap().range().unwrap(), 4..9);
        assert!(
            pattern
                .find(b"headabcX\xffzEND", 0, &mut work)
                .unwrap()
                .is_none()
        );
        let deferred = Pattern::compile(b"^abcdef%", true, memory).unwrap();
        assert!(deferred.find(b"abcde", 0, &mut work).unwrap().is_none());
        assert!(deferred.find(b"abcdef", 0, &mut work).is_err());
    }

    #[test]
    fn minimal_dot_preserves_capture_undo_and_deferred_errors() {
        let compile = |bytes: &[u8]| Pattern::compile(bytes, true, Memory::default()).unwrap();
        let mut work = Work::default();
        let mut source = [b'x'; 136];
        source[64..72].copy_from_slice(b"|endbad_");
        source[128..].copy_from_slice(b"|endtail");

        let pattern = compile(b"^(.-|end)()tail$");
        let found = pattern.find(&source, 0, &mut work).unwrap().unwrap();
        assert_eq!(found.end, source.len());
        assert_eq!(found.capture(0).unwrap().range().unwrap(), 0..132);
        let position = found.capture(1).unwrap();
        assert!(position.position());
        assert_eq!(position.start, 132);

        let deferred = compile(b"^.-|end%");
        assert!(
            deferred
                .find(&source[..67], 0, &mut work)
                .unwrap()
                .is_none()
        );
        assert!(deferred.find(&source, 0, &mut work).is_err());
    }

    #[test]
    fn greedy_scan_keeps_capture_order_and_the_minimum_length() {
        let compile = |bytes: &[u8]| Pattern::compile(bytes, true, Memory::default()).unwrap();
        let mut work = Work::default();
        let mut source = [b'x'; 256];
        source[..8].copy_from_slice(b"|headend");
        source[64..72].copy_from_slice(b"|headend");
        source[128..136].copy_from_slice(b"|headbad");

        let pattern = compile(b"^(.*|head)()end");
        let found = pattern.find(&source, 0, &mut work).unwrap().unwrap();
        assert_eq!(found.end, 72);
        assert_eq!(found.capture(0).unwrap().range().unwrap(), 0..69);
        assert!(found.capture(1).unwrap().position());
        assert_eq!(found.capture(1).unwrap().start, 69);

        source[64..].fill(b'x');
        let plus = compile(b"^.+|head");
        assert!(plus.find(&source, 0, &mut work).unwrap().is_none());
    }

    #[test]
    fn end_bounds_preserve_repeat_order_and_captures() {
        let mut work = Work::default();
        let compile = |bytes: &[u8]| Pattern::compile(bytes, true, Memory::default()).unwrap();
        let source = b"baaaabx";
        for (pattern, first, second) in [
            (b"^([ab]-)([ab]?[ab]?)x$".as_slice(), 0..4, 4..6),
            (b"^([ab]*)([ab]?[ab]?)x$", 0..6, 6..6),
        ] {
            let found = compile(pattern)
                .find(source, 0, &mut work)
                .unwrap()
                .unwrap();
            assert_eq!(found.end, source.len());
            assert_eq!(found.capture(0).unwrap().range().unwrap(), first);
            assert_eq!(found.capture(1).unwrap().range().unwrap(), second);
        }

        assert!(
            compile(b"^a+bc$")
                .find(b"bc", 0, &mut work)
                .unwrap()
                .is_none()
        );
        assert!(
            compile(b"^a+bc$")
                .find(b"a", 0, &mut work)
                .unwrap()
                .is_none()
        );
        assert!(compile(b"^a-%1$").find(b"aa", 0, &mut work).is_err());
    }

    #[test]
    fn required_class_skips_only_positions_that_cannot_match() {
        let compile = |bytes: &[u8]| Pattern::compile(bytes, true, Memory::default()).unwrap();
        let mut work = Work::default();
        let deferred = compile(b"%d[");
        assert!(deferred.find(b"abc", 0, &mut work).unwrap().is_none());
        assert!(deferred.find(b"abc1", 0, &mut work).is_err());
        assert!(
            compile(b"^%d")
                .find(b"abc1", 0, &mut work)
                .unwrap()
                .is_none()
        );

        for (pat, expected) in [
            (b"%d+".as_slice(), (3, 5)),
            (b"%d?", (0, 0)),
            (b"%d-", (0, 0)),
            (b"%d*", (0, 0)),
            (b"[\xff0-9]", (1, 2)),
            (b"%z", (2, 3)),
        ] {
            let matched = compile(pat)
                .find(b"a\xff\x0042", 0, &mut work)
                .unwrap()
                .unwrap();
            assert_eq!((matched.start, matched.end), expected);
        }
    }

    #[test]
    fn dense_literal_search_keeps_first_match_across_blocks_and_binary_tails() {
        for needle in [
            b"\0\xff".as_slice(),
            b"\xff\0",
            b"::",
            b"\0a\0b\xff",
            b"xxxYx",
        ] {
            for len in 0..=68 {
                let mut bytes = vec![b'x'; len];
                if let Some(last) = bytes.last_mut() {
                    *last = needle[0];
                }
                assert_eq!(find_dense_literal(&bytes, needle, 0), None);
                for start in 0..(len + 1).saturating_sub(needle.len()) {
                    let mut subject = bytes.clone();
                    subject[start..start + needle.len()].copy_from_slice(needle);
                    let expected = subject
                        .windows(needle.len())
                        .position(|window| window == needle);
                    for anchor in [0, needle.len() - 1] {
                        assert_eq!(find_dense_literal(&subject, needle, anchor), expected);
                    }
                }
            }
        }
    }

    #[test]
    fn balance_counts_nested_and_identical_delimiters_across_blocks() {
        for close in [32, 33, 34, 64, 65, 66, 98] {
            let mut bytes = [b'x'; 102];
            bytes[1] = 0;
            bytes[close - 1] = 0;
            bytes[close] = 255;
            bytes[close + 1] = 255;
            assert_eq!(balance_end(&bytes, 0, 0, 255), None);
            assert_eq!(balance_end(&bytes[..close + 1], 1, 0, 255), None);
            assert_eq!(balance_end(&bytes, 1, 0, 255), Some(close + 2));
            assert_eq!(balance_end(&bytes, 1, 0, 0), Some(close));
        }
    }

    #[test]
    fn range_set_runs_match_bitmap_membership_across_blocks() {
        for (first, last, paired) in [
            (0, 0, false),
            (0, 63, false),
            (22, 38, false),
            (91, 97, false),
            (128, 191, false),
            (250, 255, false),
            (0, 0, true),
            (65, 90, true),
            (130, 159, true),
            (194, 223, true),
        ] {
            let mut set = [0u64; 4];
            for byte in first..=last {
                set[usize::from(byte / 64)] |= 1 << (byte % 64);
                if paired {
                    set[usize::from(byte / 64)] |= 1 << ((byte ^ 0x20) % 64);
                }
            }
            let mut bytes = [first; 73];
            let excluded = set.map(|word| !word);
            for index in [0, 1, 3, 4, 5, 31, 32, 33, 63, 64, 72] {
                for byte in 0..=u8::MAX {
                    bytes[index] = byte;
                    let end = bytes
                        .iter()
                        .position(|&byte| !set_has(&set, byte))
                        .unwrap_or(bytes.len());
                    assert_eq!(range_set_run(&bytes, &set), Some(end));
                    assert_eq!(class_run::<false>(&bytes, &set), end);
                    assert_eq!(class_run::<true>(&bytes, &excluded), end);
                }
                bytes[index] = first;
            }
        }
        assert_eq!(range_set_run(&[0; 64], &[0b101, 0, 0, 0]), None);
        assert_eq!(range_set_run(&[63; 64], &[1 << 63, 1, 0, 0]), None);
    }

    #[test]
    fn ascii_alphanumeric_runs_match_bitmap_membership() {
        let [low, high] = const { crate::locale::ascii_class_bits(b'w') };
        let set = [low, high, 0, 0];
        let mut bytes = [b'x'; 129];
        for index in [0, 1, 31, 32, 63, 64, 128] {
            for byte in 0..=u8::MAX {
                bytes[index] = byte;
                let expected = if set_has(&set, byte) {
                    bytes.len()
                } else {
                    index
                };
                assert_eq!(range_set_run(&bytes, &set), Some(expected));
            }
            bytes[index] = b'x';
        }
    }

    #[test]
    fn ascii_class_runs_match_bitmap_membership() {
        for (class, member, nonmember) in
            [(b's', b' ', b'x'), (b'x', b'A', b'x'), (b'w', b'A', b'~')]
        {
            let [low, high] = crate::locale::ascii_class_bits(class);
            let set = [low, high, 0, 0];
            for (set, fill) in [(set, member), (set.map(|word| !word), nonmember)] {
                let mut bytes = [fill; 65];
                for index in 24..=34 {
                    for byte in 0..=u8::MAX {
                        bytes[index] = byte;
                        let end = if set_has(&set, byte) {
                            bytes.len()
                        } else {
                            index
                        };
                        assert_eq!(range_set_run(&bytes, &set), Some(end));
                    }
                    bytes[index] = fill;
                }
            }
        }
    }

    #[test]
    fn negated_set_runs_stop_at_the_first_excluded_byte() {
        for excluded in [b"".as_slice(), b"\0", b"\r\n", b"\xff", b"0123456789"] {
            let mut set = [u64::MAX; 4];
            for &byte in excluded {
                set[usize::from(byte / 64)] &= !(1 << (byte % 64));
            }
            for index in [0, 1, 31, 32, 33, 63, 64, 72] {
                let mut bytes = [b'A'; 73];
                for byte in 0..=u8::MAX {
                    bytes[index] = byte;
                    let end = if excluded.contains(&byte) {
                        index
                    } else {
                        bytes.len()
                    };
                    assert_eq!(range_set_run(&bytes, &set), Some(end));
                }
            }
        }
    }

    #[test]
    fn byte_scans_preserve_word_block_and_tail_boundaries() {
        for needle in 0..=u8::MAX {
            // A lane differing by one can inherit a borrow from a match.
            let fill = needle ^ 1;
            let mut bytes = [fill; 76];
            for start in 0..8 {
                for len in 0..=68 {
                    let text = &bytes[start..start + len];
                    assert_eq!(find_byte(text, needle), None);
                    assert_eq!(byte_run(text, fill), len);
                    for index in 0..len {
                        bytes[start + index] = needle;
                        let text = &bytes[start..start + len];
                        assert_eq!(find_byte(text, needle), Some(index));
                        assert_eq!(byte_run(text, fill), index);
                        bytes[start + index] = fill;
                    }
                }
            }
        }
    }
}

#[cfg(test)]
#[test]
fn byte_block_masks_select_the_first_matching_lane() {
    // Cover empty/partial blocks, both sides of every vector boundary,
    // all possible needle values and arbitrary unaligned starting slices.
    for byte in 0u8..=255 {
        let mut data = [byte.wrapping_add(1); 100];
        for len in 0..=96 {
            let start = len % 4;
            assert_eq!(find_byte_in_blocks(&data[start..start + len], byte), None);
            if len != 0 {
                let first = (usize::from(byte) * 17 + len * 3) % len;
                data[start + first] = byte;
                data[start + len - 1] = byte;
                assert_eq!(
                    find_byte_in_blocks(&data[start..start + len], byte),
                    Some(first)
                );
                data[start + first] = byte.wrapping_add(1);
                data[start + len - 1] = byte.wrapping_add(1);
            }
        }
    }
}

#[cfg(test)]
#[test]
fn delimiter_masks_match_scalar_at_every_boundary() {
    for len in 0..=96usize {
        let mut bytes = [0xa5u8; 100];
        let start = len % 4;
        for at in 0..len {
            bytes[start + at] = b']';
            let view = &bytes[start..start + len];
            for needles in [[b']', b'[', b'\n', b'\r'], [0xff, b']', 0, b'\n']] {
                assert_eq!(
                    scan_delimiters(view, needles),
                    view.iter()
                        .position(|b| needles.contains(b))
                        .unwrap_or(view.len())
                );
            }
            assert_eq!(scan_delimiters(view, [b'\n', b'\r']), len);
            bytes[start + at] = 0xa5;
        }
    }
}
