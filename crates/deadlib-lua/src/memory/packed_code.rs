//! The immutable bytecode and its per-instruction metadata share a block.
use super::fallible;
use crate::{
    Error,
    bytecode::{Instruction, InstructionMetadata},
};
use std::{fmt, mem::MaybeUninit, slice};

type Word = MaybeUninit<u32>;
const _: () = {
    assert!(align_of::<Instruction>() <= align_of::<Word>());
    assert!(align_of::<InstructionMetadata>() <= align_of::<Word>());
    assert!(size_of::<Instruction>() % align_of::<InstructionMetadata>() == 0);
    assert!((size_of::<Instruction>() + size_of::<InstructionMetadata>()) % size_of::<Word>() == 0);
};

/// Most compiler records either discharge their own line or no hook at all.
/// Unequal small lines remain inline; arbitrary u32 pairs use a side table.
#[derive(Clone, Copy, Debug, Default)]
#[repr(transparent)]
pub(crate) struct EncodedLines(u32);

impl EncodedLines {
    const KIND: u32 = 1 << 30;
    const MASK: u32 = Self::KIND - 1;

    #[inline]
    fn common_hook(self, line: u32) -> u32 {
        line & 0u32.wrapping_sub((self.0 >> 30) & 1)
    }
    #[inline]
    fn decode(self, extra: &[[u32; 2]]) -> [u32; 2] {
        let value = self.0 & Self::MASK;
        if self.0 >> 31 == 0 {
            [value, self.common_hook(value)]
        } else if self.0 >> 30 == 2 {
            [value & 0x7fff, value >> 15]
        } else {
            extra[value as usize]
        }
    }
    #[inline]
    fn line(self, extra: &[[u32; 2]]) -> u32 {
        let value = self.0 & Self::MASK;
        if self.0 >> 31 == 0 {
            value
        } else if self.0 >> 30 == 2 {
            value & 0x7fff
        } else {
            extra[value as usize][0]
        }
    }
    #[inline]
    fn hook(self, extra: &[[u32; 2]]) -> u32 {
        let value = self.0 & Self::MASK;
        if self.0 >> 31 == 0 {
            self.common_hook(value)
        } else if self.0 >> 30 == 2 {
            value >> 15
        } else {
            extra[value as usize][1]
        }
    }
}

#[derive(Default)]
pub(crate) struct LinePool {
    extra: Vec<[u32; 2]>,
}
impl LinePool {
    pub(crate) fn clear(&mut self) {
        self.extra.clear();
    }
    #[inline]
    pub(crate) fn decode(&self, lines: EncodedLines) -> [u32; 2] {
        lines.decode(&self.extra)
    }
    #[inline]
    pub(crate) fn hook(&self, lines: EncodedLines) -> u32 {
        lines.hook(&self.extra)
    }
    #[inline]
    pub(crate) fn line(&self, lines: EncodedLines) -> u32 {
        lines.line(&self.extra)
    }

    /// The common emitter changes only the presence of its own hook line.
    /// Avoid decoding and re-encoding a complete pair for that case.
    #[inline]
    pub(crate) fn replace_hook(
        &mut self,
        old: EncodedLines,
        hook: u32,
    ) -> Result<(EncodedLines, bool), Error> {
        let raw = old.0;
        if raw >> 31 == 0 {
            let line = raw & EncodedLines::MASK;
            if hook == 0 || hook == line {
                let previous = raw & EncodedLines::KIND != 0 && line != 0;
                let encoded = line | (u32::from(hook != 0) << 30);
                return Ok((EncodedLines(encoded), previous));
            }
        }
        self.replace_hook_rare(old, hook)
    }

    #[cold]
    #[inline(never)]
    fn replace_hook_rare(
        &mut self,
        old: EncodedLines,
        hook: u32,
    ) -> Result<(EncodedLines, bool), Error> {
        let [line, previous] = self.decode(old);
        Ok((self.encode(line, hook)?, previous != 0))
    }

    #[inline]
    pub(crate) fn replace_line(
        &mut self,
        old: EncodedLines,
        line: u32,
    ) -> Result<EncodedLines, Error> {
        let raw = old.0;
        if raw >> 31 == 0 {
            let previous = raw & EncodedLines::MASK;
            if raw & EncodedLines::KIND == 0 || previous == 0 {
                return self.initial(line, false);
            }
            if previous == line {
                return Ok(old);
            }
        }
        self.replace_line_rare(old, line)
    }

    #[cold]
    #[inline(never)]
    fn replace_line_rare(&mut self, old: EncodedLines, line: u32) -> Result<EncodedLines, Error> {
        let hook = self.hook(old);
        self.encode(line, hook)
    }

    #[inline]
    pub(crate) fn without_hook(&mut self, old: EncodedLines) -> Result<EncodedLines, Error> {
        if old.0 >> 31 == 0 {
            Ok(EncodedLines(old.0 & EncodedLines::MASK))
        } else {
            self.replace_hook_rare(old, 0).map(|(lines, _)| lines)
        }
    }

    #[inline]
    pub(crate) fn initial(&mut self, line: u32, hook: bool) -> Result<EncodedLines, Error> {
        if line < EncodedLines::KIND {
            Ok(EncodedLines(line | (u32::from(hook) << 30)))
        } else {
            self.encode_wide(line, if hook { line } else { 0 })
        }
    }
    #[inline]
    pub(crate) fn encode(&mut self, line: u32, hook: u32) -> Result<EncodedLines, Error> {
        if line < EncodedLines::KIND && (hook == 0 || hook == line) {
            Ok(EncodedLines(
                line | if hook == 0 { 0 } else { EncodedLines::KIND },
            ))
        } else if line < (1 << 15) && hook < (1 << 15) {
            Ok(EncodedLines((2 << 30) | line | (hook << 15)))
        } else {
            self.encode_wide(line, hook)
        }
    }
    #[cold]
    #[inline(never)]
    fn encode_wide(&mut self, line: u32, hook: u32) -> Result<EncodedLines, Error> {
        let index = u32::try_from(self.extra.len())
            .ok()
            .filter(|&i| i < EncodedLines::KIND)
            .ok_or_else(Error::memory)?;
        fallible::reserve(&mut self.extra, 1)?;
        self.extra.push([line, hook]);
        Ok(EncodedLines((3 << 30) | index))
    }
}

#[derive(Clone, Copy, Debug)]
#[repr(C)]
pub(crate) struct CompactMetadata {
    pub(crate) lines: EncodedLines,
    pub(crate) gc_live: u32,
}
const _: () = assert!(size_of::<CompactMetadata>() == 8);

fn biased_line(line: u32, bias: u32) -> u32 {
    if line == 0 {
        0
    } else {
        line.wrapping_add(bias)
    }
}

/// All published instructions use the same compact metadata record.
#[derive(Clone, Copy)]
pub(crate) struct MetadataView<'a> {
    values: &'a [CompactMetadata],
    extra: &'a [[u32; 2]],
}
impl<'a> MetadataView<'a> {
    #[inline]
    pub(crate) fn len(self) -> usize {
        self.values.len()
    }
    #[inline]
    pub(crate) fn at(self, index: usize) -> InstructionMetadata {
        let value = self.values[index];
        let [line, hook] = value.lines.decode(self.extra);
        InstructionMetadata {
            line,
            hook_line: hook,
            gc_live: value.gc_live,
        }
    }
    #[inline]
    pub(crate) fn live_at(self, index: usize) -> u32 {
        self.values[index].gc_live
    }
    #[inline]
    pub(crate) fn line_at(self, index: usize) -> u32 {
        self.values[index].lines.line(self.extra)
    }
    #[cfg(test)]
    #[inline]
    pub(crate) fn hook_at(self, index: usize) -> u32 {
        self.values[index].lines.hook(self.extra)
    }
    pub(crate) fn invalid_live_maps(self, count: usize) -> bool {
        self.values
            .iter()
            .any(|m| (m.gc_live as u16 as usize) >= count || ((m.gc_live >> 16) as usize) >= count)
    }
    #[inline]
    pub(crate) fn get(self, index: usize) -> Option<InstructionMetadata> {
        (index < self.len()).then(|| self.at(index))
    }
    pub(crate) fn iter(
        self,
    ) -> impl DoubleEndedIterator<Item = InstructionMetadata> + ExactSizeIterator + 'a {
        (0..self.len()).map(move |index| self.at(index))
    }
    pub(crate) fn prefix(self, end: usize) -> Self {
        Self {
            values: &self.values[..end],
            ..self
        }
    }
    pub(crate) fn skip(self, start: usize) -> Self {
        Self {
            values: &self.values[start..],
            ..self
        }
    }
    #[cfg(test)]
    pub(crate) fn as_ptr(self) -> *const u8 {
        self.values.as_ptr().cast()
    }
}
impl fmt::Debug for MetadataView<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_list().entries(self.iter()).finish()
    }
}

#[derive(Clone, Default)]
pub(crate) struct PackedCode {
    words: Vec<Word>,
    count: usize,
    #[cfg(test)]
    missing_metadata: bool,
}

impl PackedCode {
    const WORDS_PER_CODE: usize = size_of::<Instruction>() / size_of::<Word>();
    pub(crate) fn byte_count(count: usize) -> Option<usize> {
        count.checked_mul(Self::COMPACT_WORDS * size_of::<Word>())
    }

    /// Bound the complete packed layout for a cache reader before allocating.
    pub(crate) fn line_pair_bytes(line: u32, hook: u32) -> usize {
        if (line < EncodedLines::KIND && (hook == 0 || hook == line))
            || (line < (1 << 15) && hook < (1 << 15))
        {
            0
        } else {
            size_of::<[u32; 2]>()
        }
    }

    pub(crate) fn try_write(
        &mut self,
        count: usize,
        mut emit: impl FnMut(usize) -> Result<(Instruction, InstructionMetadata), Error>,
    ) -> Result<(), Error> {
        let mut lines = LinePool::default();
        self.try_write_compact(count, &mut lines, |pc, lines| {
            let (instruction, metadata) = emit(pc)?;
            Ok((
                instruction,
                CompactMetadata {
                    lines: lines.encode(metadata.line, metadata.hook_line)?,
                    gc_live: metadata.gc_live,
                },
            ))
        })
    }

    const COMPACT_WORDS: usize =
        (size_of::<Instruction>() + size_of::<CompactMetadata>()) / size_of::<Word>();

    fn append_line_pairs(words: &mut Vec<Word>, lines: &LinePool) -> Result<(), Error> {
        let additional = lines.extra.len().checked_mul(2).ok_or_else(Error::memory)?;
        let required = words
            .len()
            .checked_add(additional)
            .ok_or_else(Error::memory)?;
        fallible::reserve_exact(words, required)?;
        for &[line, hook] in &lines.extra {
            words.push(Word::new(line));
            words.push(Word::new(hook));
        }
        Ok(())
    }

    pub(crate) fn try_write_compact(
        &mut self,
        count: usize,
        lines: &mut LinePool,
        mut emit: impl FnMut(usize, &mut LinePool) -> Result<(Instruction, CompactMetadata), Error>,
    ) -> Result<(), Error> {
        let words = count
            .checked_mul(Self::COMPACT_WORDS)
            .ok_or_else(Error::memory)?;
        if words > self.words.capacity() {
            self.words = fallible::with_capacity(words)?;
        }
        self.count = 0;
        #[cfg(test)]
        {
            self.missing_metadata = false;
        }
        // SAFETY: the reserved block covers two aligned columns. Overflow
        // pairs are collected separately until the raw column writes finish.
        unsafe {
            let code = self.words.as_mut_ptr().cast::<Instruction>();
            let metadata = code.add(count).cast::<CompactMetadata>();
            for pc in 0..count {
                let (instruction, info) = emit(pc, lines)?;
                code.add(pc).write(instruction);
                metadata.add(pc).write(info);
            }
            self.words.set_len(words);
        }
        Self::append_line_pairs(&mut self.words, lines)?;
        self.count = count;
        Ok(())
    }

    pub(crate) fn fits_ast_scratch<T>(count: usize, arena: &super::AstBuffer<T>) -> bool {
        align_of::<T>() >= align_of::<Word>()
            && count
                .checked_mul(size_of::<Instruction>())
                .is_some_and(|bytes| bytes <= arena.capacity() * size_of::<T>())
    }

    pub(crate) fn ast_scratch_words<T>(
        count: usize,
        arena: &mut super::AstBuffer<T>,
    ) -> &mut [Word] {
        assert!(Self::fits_ast_scratch(count, arena));
        arena.clear();
        // SAFETY: the arena owns or exclusively borrows its aligned capacity.
        // Its cleared length exposes no initialized values into this view.
        unsafe {
            slice::from_raw_parts_mut(arena.allocation_ptr().cast(), count * Self::WORDS_PER_CODE)
        }
    }

    pub(crate) fn fits_scratch<T>(count: usize, arena: &Vec<T>) -> bool {
        align_of::<T>() >= align_of::<Word>()
            && count
                .checked_mul(size_of::<Instruction>())
                .is_some_and(|bytes| bytes <= arena.capacity() * size_of::<T>())
    }

    pub(crate) fn scratch_words<T>(count: usize, arena: &mut Vec<T>) -> &mut [Word] {
        assert!(Self::fits_scratch(count, arena));
        arena.clear();
        // SAFETY: the arena owns this many aligned words. Clearing its
        // length leaves no live elements to alias the temporary word view.
        unsafe {
            slice::from_raw_parts_mut(arena.as_mut_ptr().cast(), count * Self::WORDS_PER_CODE)
        }
    }

    /// Publish columns in the allocation that held the interleaved records.
    /// Lowering can read instructions at any index and metadata at its own
    /// index. Earlier records already contain their published metadata.
    #[cold]
    pub(crate) fn try_write_reusing<T: Copy>(
        &mut self,
        records: &mut Vec<T>,
        scratch: &mut [Word],
        lines: &mut LinePool,
        mut emit: impl FnMut(
            &[T],
            usize,
            &mut LinePool,
        ) -> Result<(Instruction, CompactMetadata), Error>,
        store_metadata: impl Fn(&mut T, CompactMetadata),
        read_metadata: impl Fn(&T) -> CompactMetadata,
    ) -> Result<(), Error> {
        const {
            assert!(size_of::<T>() == size_of::<Instruction>() + size_of::<CompactMetadata>());
            assert!(align_of::<T>() == align_of::<Word>());
        }
        let count = records.len();
        let code_words = count * Self::WORDS_PER_CODE;
        let scratch = &mut scratch[..code_words];
        for pc in 0..count {
            let (instruction, metadata) = emit(records, pc, lines)?;
            // SAFETY: scratch covers the full aligned instruction column.
            unsafe {
                scratch
                    .as_mut_ptr()
                    .cast::<Instruction>()
                    .add(pc)
                    .write(instruction)
            };
            store_metadata(&mut records[pc], metadata);
        }
        let (data, _, capacity) = std::mem::take(records).into_raw_parts();
        let words = count * Self::COMPACT_WORDS;
        // SAFETY: both representations have the same size and alignment,
        // records need no drop, and no references to those records escape.
        unsafe {
            let mut storage =
                Vec::from_raw_parts(data.cast::<Word>(), 0, capacity * Self::COMPACT_WORDS);
            let start = storage.as_mut_ptr();
            let metadata = start.add(code_words).cast::<CompactMetadata>();
            // The destination is at or after the end of the earlier records.
            // Visit in reverse so each complete record is still initialized.
            for pc in (0..count).rev() {
                let value = read_metadata(&*start.cast::<T>().add(pc));
                metadata.add(pc).write(value);
            }
            start.copy_from_nonoverlapping(scratch.as_ptr(), code_words);
            storage.set_len(words);
            Self::append_line_pairs(&mut storage, lines)?;
            self.words = storage;
        }
        self.count = count;
        Ok(())
    }

    pub(crate) fn try_copy_from(
        &mut self,
        instructions: &[Instruction],
        metadata: &[InstructionMetadata],
    ) -> Result<(), Error> {
        assert_eq!(instructions.len(), metadata.len());
        self.try_write(instructions.len(), |pc| {
            Ok((instructions[pc], metadata[pc]))
        })
    }

    #[inline]
    pub(crate) fn code(&self) -> &[Instruction] {
        // SAFETY: count changes only after every instruction is initialized.
        unsafe { slice::from_raw_parts(self.words.as_ptr().cast(), self.count) }
    }

    #[inline]
    fn compact_record(&self, pc: usize) -> CompactMetadata {
        let count = self.count;
        assert!(pc < count);
        // SAFETY: the packed count describes the initialized metadata column.
        unsafe {
            *self
                .words
                .as_ptr()
                .cast::<Instruction>()
                .add(count)
                .cast::<CompactMetadata>()
                .add(pc)
        }
    }

    #[cold]
    #[inline(never)]
    fn overflow_pair(&self, index: usize) -> [u32; 2] {
        let main = self.count * Self::COMPACT_WORDS;
        let offset = main + index * 2;
        let pair = &self.words[offset..offset + 2];
        // SAFETY: appended overflow pairs consist of two initialized u32 words.
        unsafe { [pair[0].assume_init(), pair[1].assume_init()] }
    }

    #[inline]
    pub(crate) fn live_at(&self, pc: usize) -> u32 {
        self.compact_record(pc).gc_live
    }

    #[inline]
    pub(crate) fn line_at(&self, pc: usize) -> u32 {
        let encoded = self.compact_record(pc).lines.0;
        let value = encoded & EncodedLines::MASK;
        let line = if encoded >> 31 == 0 {
            value
        } else if encoded >> 30 == 2 {
            value & 0x7fff
        } else {
            self.overflow_pair(value as usize)[0]
        };
        line
    }

    #[inline]
    pub(crate) fn hook_at(&self, pc: usize) -> u32 {
        let encoded = self.compact_record(pc).lines.0;
        let value = encoded & EncodedLines::MASK;
        let line = if encoded >> 31 == 0 {
            EncodedLines(encoded).common_hook(value)
        } else if encoded >> 30 == 2 {
            value >> 15
        } else {
            self.overflow_pair(value as usize)[1]
        };
        line
    }
    #[inline]
    pub(crate) fn metadata(&self) -> MetadataView<'_> {
        #[cfg(test)]
        if self.missing_metadata {
            return MetadataView {
                values: &[],
                extra: &[],
            };
        }
        // SAFETY: count describes the two initialized columns, followed
        // by pairs of overflow words. The side table may be empty.
        unsafe {
            let code = self.words.as_ptr().cast::<Instruction>();
            let main_words = self.count * Self::COMPACT_WORDS;
            let extra_words = self.words.len() - main_words;
            debug_assert_eq!(extra_words % 2, 0);
            MetadataView {
                values: slice::from_raw_parts(code.add(self.count).cast(), self.count),
                extra: slice::from_raw_parts(
                    self.words.as_ptr().add(main_words).cast::<[u32; 2]>(),
                    extra_words / 2,
                ),
            }
        }
    }

    pub(crate) fn shift_lines(&mut self, bias: u32) -> Result<(), Error> {
        if bias == 0 {
            return Ok(());
        }
        let start = self.count * Self::WORDS_PER_CODE;
        for pc in 0..self.count {
            let offset = start + pc * 2;
            // SAFETY: this is the initialized encoded-line column.
            let raw = unsafe { self.words[offset].assume_init() };
            if raw >> 31 == 0 {
                let old = raw & EncodedLines::MASK;
                let line = biased_line(old, bias);
                if line < EncodedLines::KIND {
                    self.words[offset] = Word::new(line | (raw & EncodedLines::KIND));
                    continue;
                }
            }
            self.shift_rare_pair(pc, offset, bias)?;
        }
        Ok(())
    }

    #[cold]
    #[inline(never)]
    fn shift_rare_pair(&mut self, pc: usize, offset: usize, bias: u32) -> Result<(), Error> {
        let old = self.metadata().at(pc);
        let line = biased_line(old.line, bias);
        let hook = biased_line(old.hook_line, bias);
        let raw = if line < EncodedLines::KIND && (hook == 0 || hook == line) {
            line | if hook == 0 { 0 } else { EncodedLines::KIND }
        } else if line < (1 << 15) && hook < (1 << 15) {
            (2 << 30) | line | (hook << 15)
        } else {
            let index = u32::try_from((self.words.len() - self.count * Self::COMPACT_WORDS) / 2)
                .ok()
                .filter(|&index| index < EncodedLines::KIND)
                .ok_or_else(Error::memory)?;
            fallible::reserve(&mut self.words, 2)?;
            self.words.push(Word::new(line));
            self.words.push(Word::new(hook));
            (3 << 30) | index
        };
        self.words[offset] = Word::new(raw);
        Ok(())
    }

    #[cfg(test)]
    pub(crate) fn set_test_gc_live(&mut self, pc: usize, map: u32) {
        assert!(pc < self.count);
        // SAFETY: this is an initialized compact record in the allocation.
        unsafe {
            let code = self.words.as_mut_ptr().cast::<Instruction>();
            (*code.add(self.count).cast::<CompactMetadata>().add(pc)).gc_live = map;
        }
    }

    #[cfg(test)]
    pub(crate) fn code_mut(&mut self) -> &mut [Instruction] {
        // SAFETY: the exclusive borrow covers the initialized instructions.
        unsafe { slice::from_raw_parts_mut(self.words.as_mut_ptr().cast(), self.count) }
    }

    #[cfg(test)]
    pub(crate) fn omit_metadata(&mut self) {
        self.missing_metadata = true;
    }

    pub(crate) fn heap_bytes(&self) -> usize {
        self.words.capacity() * size_of::<Word>()
    }
}

impl fmt::Debug for PackedCode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("PackedCode")
            .field("code", &self.code())
            .field("metadata", &self.metadata())
            .finish()
    }
}

#[cfg(test)]
#[test]
fn compact_line_pairs_preserve_all_u32_values_and_relocation() {
    use crate::bytecode::Op;
    let mut pool = LinePool::default();
    let pairs = [
        [0, 0],
        [42, 0],
        [42, 42],
        [42, 37],
        [0, 7],
        [1 << 29, 1 << 29],
        [u32::MAX, 0],
        [u32::MAX - 3, u32::MAX],
    ];
    let records = pairs.map(|[line, hook]| pool.encode(line, hook).unwrap());
    for (&encoded, &expected) in records.iter().zip(&pairs) {
        assert_eq!(pool.decode(encoded), expected);
        assert_eq!(pool.hook(encoded), expected[1]);
    }
    assert_eq!(pool.extra.len(), 2);
    let mut code = PackedCode::default();
    let instruction = Instruction {
        op: Op::Return,
        a: 0,
        b: 0,
        c: 0,
    };
    code.try_write_compact(records.len(), &mut pool, |pc, _| {
        Ok((
            instruction,
            CompactMetadata {
                lines: records[pc],
                gc_live: pc as u32,
            },
        ))
    })
    .unwrap();
    for (pc, &[line, hook]) in pairs.iter().enumerate() {
        let meta = code.metadata().at(pc);
        assert_eq!(
            [meta.line, meta.hook_line, meta.gc_live],
            [line, hook, pc as u32]
        );
    }
    code.shift_lines(19).unwrap();
    for (pc, &[line, hook]) in pairs.iter().enumerate() {
        let view = code.metadata();
        assert_eq!(view.line_at(pc), biased_line(line, 19));
        assert_eq!(view.hook_at(pc), biased_line(hook, 19));
        assert_eq!(view.live_at(pc), pc as u32);
    }
    code.shift_lines(u32::MAX - 18).unwrap();
    code.shift_lines(1).unwrap();
    for (pc, &[line, hook]) in pairs.iter().enumerate() {
        let view = code.metadata();
        let shifted = |line| biased_line(biased_line(biased_line(line, 19), u32::MAX - 18), 1);
        assert_eq!(view.line_at(pc), shifted(line));
        assert_eq!(view.hook_at(pc), shifted(hook));
    }
}

#[cfg(test)]
#[test]
fn packed_emitter_transfer_keeps_overflow_pairs_and_live_maps() {
    use crate::bytecode::Op;
    #[derive(Clone, Copy)]
    #[repr(C)]
    struct Record {
        instruction: Instruction,
        metadata: CompactMetadata,
    }
    let mut pool = LinePool::default();
    let mut records = Vec::with_capacity(8);
    for pc in 0..4 {
        records.push(Record {
            instruction: Instruction {
                op: Op::Return,
                a: pc as u8,
                b: 0,
                c: 0,
            },
            metadata: CompactMetadata {
                lines: pool.encode(u32::MAX - pc, pc + 1).unwrap(),
                gc_live: pc,
            },
        });
    }
    let address = records.as_ptr().cast::<u8>();
    let mut scratch = [Word::uninit(); 8];
    let mut code = PackedCode::default();
    code.try_write_reusing(
        &mut records,
        &mut scratch,
        &mut pool,
        |records, pc, _| Ok((records[pc].instruction, records[pc].metadata)),
        |record, metadata| record.metadata = metadata,
        |record| record.metadata,
    )
    .unwrap();
    assert!(records.is_empty());
    assert_eq!(code.code().as_ptr().cast::<u8>(), address);
    for pc in 0..4 {
        assert_eq!(code.code()[pc].a as usize, pc);
        let meta = code.metadata().at(pc);
        assert_eq!(
            [meta.line, meta.hook_line, meta.gc_live],
            [u32::MAX - pc as u32, pc as u32 + 1, pc as u32]
        );
    }
}

#[cfg(test)]
#[test]
fn packed_line_mutations_preserve_full_width_pairs_and_visibility() {
    let mut pool = LinePool::default();
    for (line, hook) in [
        (0, 0),
        (1, 1),
        (42, 0),
        (42, 37),
        (1 << 29, 1 << 29),
        (u32::MAX, 0),
        (u32::MAX - 1, u32::MAX),
    ] {
        let old = pool.encode(line, hook).unwrap();
        assert_eq!(pool.line(old), line);
        for new_hook in [0, line, 9, u32::MAX] {
            let (new, previous) = pool.replace_hook(old, new_hook).unwrap();
            assert_eq!(previous, hook != 0);
            assert_eq!(pool.decode(new), [line, new_hook]);
        }
        for new_line in [0, line, 9, u32::MAX] {
            let new = pool.replace_line(old, new_line).unwrap();
            assert_eq!(pool.decode(new), [new_line, hook]);
        }
        let new = pool.without_hook(old).unwrap();
        assert_eq!(pool.decode(new), [line, 0]);
    }
}
