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

/// Small map pairs use twenty line bits and a same-line hook flag. An
/// alternate layout has two eight-bit map IDs and thirteen line bits.
/// Larger IDs or lines and unequal hook lines preserve every u32 bit
/// in an overflow record.
#[derive(Clone, Copy, Debug, Default)]
#[repr(transparent)]
pub(crate) struct CompactMetadata(u32);

impl CompactMetadata {
    const EXTENDED: u32 = 1 << 31;
    const WIDE: u32 = 3 << 30;
    const INDEX_LIMIT: u32 = 1 << 30;
    const HOOK: u32 = 1 << 30;
    const EXT_HOOK: u32 = 1 << 29;
    const EXT_LINE_MASK: u32 = 0x1fff;
    const EXT_MAP_MASK: u32 = 0xffff;
    const LINE_MASK: u32 = 0xfffff;
    const MAP_MASK: u32 = 0x3ff;

    #[inline]
    fn common(line: u32, hook: u32, live: u32) -> Option<Self> {
        if hook != 0 && hook != line {
            return None;
        }
        if line <= Self::LINE_MASK && live & 0xffe0_ffe0 == 0 {
            Some(Self(
                (line << 10)
                    | (u32::from(hook != 0) << 30)
                    | (live & 0x1f)
                    | ((live >> 11) & 0x3e0),
            ))
        } else if line <= Self::EXT_LINE_MASK && live & 0xff00_ff00 == 0 {
            Some(Self(
                Self::EXTENDED
                    | (line << 16)
                    | (u32::from(hook != 0) << 29)
                    | (live & 0xff)
                    | ((live >> 8) & 0xff00),
            ))
        } else {
            None
        }
    }
    #[inline(always)]
    fn narrow(self) -> bool {
        self.0 < Self::EXTENDED
    }
    #[inline(always)]
    fn extended(self) -> bool {
        self.0 & Self::WIDE == Self::EXTENDED
    }
    #[inline(always)]
    fn ext_line(self) -> u32 {
        (self.0 >> 16) & Self::EXT_LINE_MASK
    }
    #[inline(always)]
    fn ext_hook(self) -> u32 {
        self.ext_line() & 0u32.wrapping_sub((self.0 >> 29) & 1)
    }
    #[inline(always)]
    fn ext_live(self) -> u32 {
        (self.0 & 0xff) | ((self.0 & 0xff00) << 8)
    }
    #[inline(always)]
    fn common_line(self) -> u32 {
        (self.0 >> 10) & Self::LINE_MASK
    }
    #[inline(always)]
    fn common_hook(self) -> u32 {
        self.common_line() & 0u32.wrapping_sub((self.0 >> 30) & 1)
    }
    #[inline(always)]
    fn common_live(self) -> u32 {
        (self.0 & 0x1f) | ((self.0 & 0x3e0) << 11)
    }
    #[inline(always)]
    fn index(self) -> usize {
        (self.0 & !Self::WIDE) as usize
    }
    #[inline]
    fn at(self, extra: &[[u32; 3]]) -> InstructionMetadata {
        if self.narrow() {
            InstructionMetadata {
                line: self.common_line(),
                hook_line: self.common_hook(),
                gc_live: self.common_live(),
            }
        } else if self.extended() {
            InstructionMetadata {
                line: self.ext_line(),
                hook_line: self.ext_hook(),
                gc_live: self.ext_live(),
            }
        } else {
            let [line, hook_line, gc_live] = extra[self.index()];
            InstructionMetadata {
                line,
                hook_line,
                gc_live,
            }
        }
    }
    #[inline]
    fn line(self, extra: &[[u32; 3]]) -> u32 {
        if self.narrow() {
            self.common_line()
        } else if self.extended() {
            self.ext_line()
        } else {
            extra[self.index()][0]
        }
    }
    #[inline]
    fn hook(self, extra: &[[u32; 3]]) -> u32 {
        if self.narrow() {
            self.common_hook()
        } else if self.extended() {
            self.ext_hook()
        } else {
            extra[self.index()][1]
        }
    }
    #[inline(always)]
    pub(crate) fn hook_compact(self) -> u32 {
        if self.narrow() {
            self.common_hook()
        } else {
            debug_assert!(self.extended());
            self.ext_hook()
        }
    }
    #[inline(always)]
    pub(crate) fn without_hook_compact(self) -> Self {
        if self.narrow() {
            Self(self.0 & !Self::HOOK)
        } else {
            debug_assert!(self.extended());
            Self(self.0 & !Self::EXT_HOOK)
        }
    }
    #[inline]
    fn live(self, extra: &[[u32; 3]]) -> u32 {
        if self.narrow() {
            self.common_live()
        } else if self.extended() {
            self.ext_live()
        } else {
            extra[self.index()][2]
        }
    }
}

#[derive(Default)]
pub(crate) struct MetadataPool {
    extra: Vec<[u32; 3]>,
}
impl MetadataPool {
    pub(crate) fn clear(&mut self) {
        self.extra.clear();
    }
    #[inline(always)]
    pub(crate) fn is_compact(&self) -> bool {
        self.extra.is_empty()
    }
    #[inline]
    pub(crate) fn hook(&self, info: CompactMetadata) -> u32 {
        info.hook(&self.extra)
    }
    #[inline]
    pub(crate) fn line(&self, info: CompactMetadata) -> u32 {
        info.line(&self.extra)
    }
    #[inline]
    pub(crate) fn live(&self, info: CompactMetadata) -> u32 {
        info.live(&self.extra)
    }

    #[inline]
    pub(crate) fn encode(
        &mut self,
        line: u32,
        hook: u32,
        live: u32,
    ) -> Result<CompactMetadata, Error> {
        if let Some(info) = CompactMetadata::common(line, hook, live) {
            Ok(info)
        } else {
            self.encode_wide(line, hook, live)
        }
    }
    #[cold]
    #[inline(never)]
    fn encode_wide(&mut self, line: u32, hook: u32, live: u32) -> Result<CompactMetadata, Error> {
        let index = u32::try_from(self.extra.len())
            .ok()
            .filter(|&i| i < CompactMetadata::INDEX_LIMIT)
            .ok_or_else(Error::memory)?;
        fallible::reserve(&mut self.extra, 1)?;
        self.extra.push([line, hook, live]);
        Ok(CompactMetadata(CompactMetadata::WIDE | index))
    }
    #[inline]
    pub(crate) fn initial(
        &mut self,
        line: u32,
        hook: bool,
        before: u16,
        after: u16,
    ) -> Result<CompactMetadata, Error> {
        if line <= CompactMetadata::LINE_MASK && (before | after) <= 0x1f {
            Ok(CompactMetadata(
                (line << 10)
                    | (u32::from(hook) << 30)
                    | u32::from(before)
                    | (u32::from(after) << 5),
            ))
        } else if line <= CompactMetadata::EXT_LINE_MASK && (before | after) <= 0xff {
            Ok(CompactMetadata(
                CompactMetadata::EXTENDED
                    | (line << 16)
                    | (u32::from(hook) << 29)
                    | u32::from(before)
                    | (u32::from(after) << 8),
            ))
        } else {
            self.encode_wide(
                line,
                if hook { line } else { 0 },
                u32::from(before) | (u32::from(after) << 16),
            )
        }
    }
    #[inline]
    pub(crate) fn replace_hook(
        &mut self,
        old: CompactMetadata,
        hook: u32,
    ) -> Result<(CompactMetadata, bool), Error> {
        if old.narrow() && (hook == 0 || hook == old.common_line()) {
            let previous = old.common_hook() != 0;
            return Ok((
                CompactMetadata((old.0 & !CompactMetadata::HOOK) | (u32::from(hook != 0) << 30)),
                previous,
            ));
        }
        if old.extended() && (hook == 0 || hook == old.ext_line()) {
            return Ok((
                CompactMetadata(
                    (old.0 & !CompactMetadata::EXT_HOOK) | (u32::from(hook != 0) << 29),
                ),
                old.ext_hook() != 0,
            ));
        }
        self.replace_hook_rare(old, hook)
    }
    #[cold]
    #[inline(never)]
    fn replace_hook_rare(
        &mut self,
        old: CompactMetadata,
        hook: u32,
    ) -> Result<(CompactMetadata, bool), Error> {
        let info = old.at(&self.extra);
        Ok((
            self.encode(info.line, hook, info.gc_live)?,
            info.hook_line != 0,
        ))
    }
    #[inline]
    pub(crate) fn replace_line(
        &mut self,
        old: CompactMetadata,
        line: u32,
    ) -> Result<CompactMetadata, Error> {
        if old.narrow() {
            if old.common_line() == line {
                return Ok(old);
            }
            if line <= CompactMetadata::LINE_MASK && old.common_hook() == 0 {
                return Ok(CompactMetadata(
                    (old.0 & CompactMetadata::MAP_MASK) | (line << 10),
                ));
            }
        }
        if old.extended() {
            if old.ext_line() == line {
                return Ok(old);
            }
            if line <= CompactMetadata::EXT_LINE_MASK && old.ext_hook() == 0 {
                return Ok(CompactMetadata(
                    CompactMetadata::EXTENDED
                        | (old.0 & CompactMetadata::EXT_MAP_MASK)
                        | (line << 16),
                ));
            }
        }
        self.replace_line_rare(old, line)
    }
    #[cold]
    #[inline(never)]
    fn replace_line_rare(
        &mut self,
        old: CompactMetadata,
        line: u32,
    ) -> Result<CompactMetadata, Error> {
        let info = old.at(&self.extra);
        self.encode(line, info.hook_line, info.gc_live)
    }
    #[inline]
    pub(crate) fn without_hook(&mut self, old: CompactMetadata) -> Result<CompactMetadata, Error> {
        if old.narrow() {
            Ok(CompactMetadata(old.0 & !CompactMetadata::HOOK))
        } else if old.extended() {
            Ok(CompactMetadata(old.0 & !CompactMetadata::EXT_HOOK))
        } else {
            self.replace_hook_rare(old, 0).map(|(info, _)| info)
        }
    }
    #[inline]
    pub(crate) fn reline_visible(
        &mut self,
        old: CompactMetadata,
        line: u32,
    ) -> Result<CompactMetadata, Error> {
        if old.narrow() && line <= CompactMetadata::LINE_MASK {
            return Ok(CompactMetadata(
                (old.0 & CompactMetadata::MAP_MASK) | (line << 10) | CompactMetadata::HOOK,
            ));
        }
        if old.extended() && line <= CompactMetadata::EXT_LINE_MASK {
            return Ok(CompactMetadata(
                CompactMetadata::EXTENDED
                    | (old.0 & CompactMetadata::EXT_MAP_MASK)
                    | (line << 16)
                    | CompactMetadata::EXT_HOOK,
            ));
        }
        let live = self.live(old);
        self.encode(line, line, live)
    }
    #[inline]
    pub(crate) fn replace_after(
        &mut self,
        old: CompactMetadata,
        after: u16,
    ) -> Result<CompactMetadata, Error> {
        if old.narrow() && after <= 0x1f {
            return Ok(CompactMetadata((old.0 & !0x3e0) | (u32::from(after) << 5)));
        }
        if old.extended() && after <= 0xff {
            return Ok(CompactMetadata((old.0 & !0xff00) | (u32::from(after) << 8)));
        }
        self.replace_after_rare(old, after)
    }
    #[cold]
    #[inline(never)]
    fn replace_after_rare(
        &mut self,
        old: CompactMetadata,
        after: u16,
    ) -> Result<CompactMetadata, Error> {
        let info = old.at(&self.extra);
        self.encode(
            info.line,
            info.hook_line,
            (info.gc_live & 0xffff) | (u32::from(after) << 16),
        )
    }
}

const _: () = assert!(size_of::<CompactMetadata>() == 4);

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
    extra: &'a [[u32; 3]],
}
impl<'a> MetadataView<'a> {
    #[inline]
    pub(crate) fn len(self) -> usize {
        self.values.len()
    }
    #[inline]
    pub(crate) fn at(self, index: usize) -> InstructionMetadata {
        self.values[index].at(self.extra)
    }
    #[inline]
    pub(crate) fn live_at(self, index: usize) -> u32 {
        self.values[index].live(self.extra)
    }
    #[inline]
    pub(crate) fn line_at(self, index: usize) -> u32 {
        self.values[index].line(self.extra)
    }
    #[cfg(test)]
    #[inline]
    pub(crate) fn hook_at(self, index: usize) -> u32 {
        self.values[index].hook(self.extra)
    }
    pub(crate) fn invalid_live_maps(self, count: usize) -> bool {
        self.values.iter().any(|&m| {
            if m.narrow() {
                (m.0 & 0x1f) as usize >= count || ((m.0 >> 5) & 0x1f) as usize >= count
            } else if m.extended() {
                (m.0 & 0xff) as usize >= count || ((m.0 >> 8) & 0xff) as usize >= count
            } else {
                let live = self.extra[m.index()][2];
                (live as u16 as usize) >= count || (live >> 16) as usize >= count
            }
        })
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
    pub(crate) fn metadata_extra_bytes(line: u32, hook: u32, live: u32) -> usize {
        if CompactMetadata::common(line, hook, live).is_some() {
            0
        } else {
            size_of::<[u32; 3]>()
        }
    }

    pub(crate) fn try_write(
        &mut self,
        count: usize,
        mut emit: impl FnMut(usize) -> Result<(Instruction, InstructionMetadata), Error>,
    ) -> Result<(), Error> {
        let mut lines = MetadataPool::default();
        self.try_write_compact(count, &mut lines, |pc, lines| {
            let (instruction, metadata) = emit(pc)?;
            Ok((
                instruction,
                lines.encode(metadata.line, metadata.hook_line, metadata.gc_live)?,
            ))
        })
    }

    const COMPACT_WORDS: usize =
        (size_of::<Instruction>() + size_of::<CompactMetadata>()) / size_of::<Word>();

    fn append_overflow(words: &mut Vec<Word>, lines: &MetadataPool) -> Result<(), Error> {
        let additional = lines.extra.len().checked_mul(3).ok_or_else(Error::memory)?;
        let required = words
            .len()
            .checked_add(additional)
            .ok_or_else(Error::memory)?;
        fallible::reserve_exact(words, required)?;
        for &[line, hook, live] in &lines.extra {
            words.push(Word::new(line));
            words.push(Word::new(hook));
            words.push(Word::new(live));
        }
        Ok(())
    }

    pub(crate) fn try_write_compact(
        &mut self,
        count: usize,
        lines: &mut MetadataPool,
        mut emit: impl FnMut(usize, &mut MetadataPool) -> Result<(Instruction, CompactMetadata), Error>,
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
        Self::append_overflow(&mut self.words, lines)?;
        self.count = count;
        Ok(())
    }

    /// Publish compact instructions and metadata when no wide overflow record exists.
    pub(crate) fn try_write_compact_infallible(
        &mut self,
        count: usize,
        mut emit: impl FnMut(usize) -> (Instruction, CompactMetadata),
    ) -> Result<(), Error> {
        let words = count
            .checked_mul(Self::COMPACT_WORDS)
            .ok_or_else(Error::memory)?;
        self.words.clear();
        if self.words.capacity() < words {
            fallible::reserve_exact(&mut self.words, words)?;
        }
        self.count = 0;
        #[cfg(test)]
        {
            self.missing_metadata = false;
        }
        // SAFETY: the reserved block covers two aligned columns for `count` items.
        unsafe {
            let code = self.words.as_mut_ptr().cast::<Instruction>();
            let metadata = code.add(count).cast::<CompactMetadata>();
            for pc in 0..count {
                let (instruction, info) = emit(pc);
                code.add(pc).write(instruction);
                metadata.add(pc).write(info);
            }
            self.words.set_len(words);
        }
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
        lines: &mut MetadataPool,
        mut emit: impl FnMut(
            &[T],
            usize,
            &mut MetadataPool,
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
            Self::append_overflow(&mut storage, lines)?;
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
    fn overflow(&self, index: usize) -> [u32; 3] {
        let offset = self.count * Self::COMPACT_WORDS + index * 3;
        let record = &self.words[offset..offset + 3];
        // SAFETY: appended overflow records are three initialized u32 words.
        unsafe {
            [
                record[0].assume_init(),
                record[1].assume_init(),
                record[2].assume_init(),
            ]
        }
    }
    #[inline]
    pub(crate) fn live_at(&self, pc: usize) -> u32 {
        let info = self.compact_record(pc);
        if info.narrow() {
            info.common_live()
        } else if info.extended() {
            info.ext_live()
        } else {
            self.overflow(info.index())[2]
        }
    }
    #[inline]
    pub(crate) fn line_at(&self, pc: usize) -> u32 {
        let info = self.compact_record(pc);
        if info.narrow() {
            info.common_line()
        } else if info.extended() {
            info.ext_line()
        } else {
            self.overflow(info.index())[0]
        }
    }
    #[inline]
    pub(crate) fn hook_at(&self, pc: usize) -> u32 {
        let info = self.compact_record(pc);
        if info.narrow() {
            info.common_hook()
        } else if info.extended() {
            info.ext_hook()
        } else {
            self.overflow(info.index())[1]
        }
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
            debug_assert_eq!(extra_words % 3, 0);
            MetadataView {
                values: slice::from_raw_parts(code.add(self.count).cast(), self.count),
                extra: slice::from_raw_parts(
                    self.words.as_ptr().add(main_words).cast::<[u32; 3]>(),
                    extra_words / 3,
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
            let offset = start + pc;
            // SAFETY: this is an initialized compact metadata record.
            let info = CompactMetadata(unsafe { self.words[offset].assume_init() });
            if info.narrow() {
                let line = biased_line(info.common_line(), bias);
                if line <= CompactMetadata::LINE_MASK {
                    self.words[offset] = Word::new(
                        (info.0 & (CompactMetadata::MAP_MASK | CompactMetadata::HOOK))
                            | (line << 10),
                    );
                    continue;
                }
            }
            if info.extended() {
                let line = biased_line(info.ext_line(), bias);
                if line <= CompactMetadata::EXT_LINE_MASK {
                    self.words[offset] = Word::new(
                        CompactMetadata::EXTENDED
                            | (info.0
                                & (CompactMetadata::EXT_MAP_MASK | CompactMetadata::EXT_HOOK))
                            | (line << 16),
                    );
                    continue;
                }
            }
            let old = self.metadata().at(pc);
            self.replace_record(
                offset,
                biased_line(old.line, bias),
                biased_line(old.hook_line, bias),
                old.gc_live,
            )?;
        }
        Ok(())
    }
    #[cold]
    #[inline(never)]
    fn replace_record(
        &mut self,
        offset: usize,
        line: u32,
        hook: u32,
        live: u32,
    ) -> Result<(), Error> {
        let record = if let Some(info) = CompactMetadata::common(line, hook, live) {
            info
        } else {
            let index = u32::try_from((self.words.len() - self.count * Self::COMPACT_WORDS) / 3)
                .ok()
                .filter(|&i| i < CompactMetadata::INDEX_LIMIT)
                .ok_or_else(Error::memory)?;
            fallible::reserve(&mut self.words, 3)?;
            self.words
                .extend([Word::new(line), Word::new(hook), Word::new(live)]);
            CompactMetadata(CompactMetadata::WIDE | index)
        };
        self.words[offset] = Word::new(record.0);
        Ok(())
    }
    #[cfg(test)]
    pub(crate) fn set_test_gc_live(&mut self, pc: usize, map: u32) {
        let old = self.metadata().at(pc);
        self.replace_record(
            self.count * Self::WORDS_PER_CODE + pc,
            old.line,
            old.hook_line,
            map,
        )
        .unwrap();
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
fn compact_metadata_preserves_full_lines_and_map_ids() {
    use crate::bytecode::Op;
    let mut pool = MetadataPool::default();
    let pairs = [
        [0, 0],
        [42, 0],
        [42, 42],
        [42, 37],
        [0, 7],
        [0x1fff, 0x1fff],
        [0x2000, 0],
        [0x3fff, 0x3fff],
        [0x4000, 0],
        [0x7ffff, 0x7ffff],
        [0x80000, 0],
        [0xfffff, 0xfffff],
        [0x100000, 0],
        [u32::MAX, 0],
        [u32::MAX - 3, u32::MAX],
    ];
    let maps = [
        0,
        1,
        0x1f001f,
        0x200020,
        0xff00ff,
        0x100,
        0x1000000,
        u32::MAX,
    ];
    let cases: Vec<_> = pairs
        .into_iter()
        .flat_map(|[line, hook]| maps.into_iter().map(move |live| (line, hook, live)))
        .collect();
    let records: Vec<_> = cases
        .iter()
        .map(|&(l, h, m)| pool.encode(l, h, m).unwrap())
        .collect();
    for (&record, &(line, hook, live)) in records.iter().zip(&cases) {
        let info = record.at(&pool.extra);
        assert_eq!(
            (info.line, info.hook_line, info.gc_live),
            (line, hook, live)
        );
        assert_eq!(pool.line(record), line);
        assert_eq!(pool.hook(record), hook);
        assert_eq!(pool.live(record), live);
    }
    let mut code = PackedCode::default();
    let instruction = Instruction {
        op: Op::Return,
        a: 0,
        b: 0,
        c: 0,
    };
    code.try_write_compact(records.len(), &mut pool, |pc, _| {
        Ok((instruction, records[pc]))
    })
    .unwrap();
    for (pc, &(line, hook, live)) in cases.iter().enumerate() {
        assert_eq!(
            (code.line_at(pc), code.hook_at(pc), code.live_at(pc)),
            (line, hook, live)
        );
    }
    for bias in [19, u32::MAX - 18, 1] {
        code.shift_lines(bias).unwrap();
    }
    for (pc, &(line, hook, live)) in cases.iter().enumerate() {
        let shifted = |line| biased_line(biased_line(biased_line(line, 19), u32::MAX - 18), 1);
        let view = code.metadata();
        assert_eq!(
            (view.line_at(pc), view.hook_at(pc), view.live_at(pc)),
            (shifted(line), shifted(hook), live)
        );
    }
}

#[cfg(test)]
#[test]
fn compact_emitter_transfer_keeps_overflow_records() {
    use crate::bytecode::Op;
    #[derive(Clone, Copy)]
    #[repr(C)]
    struct Record {
        instruction: Instruction,
        metadata: CompactMetadata,
    }
    let mut pool = MetadataPool::default();
    let mut records = Vec::with_capacity(8);
    for pc in 0..4 {
        records.push(Record {
            instruction: Instruction {
                op: Op::Return,
                a: pc as u8,
                b: 0,
                c: 0,
            },
            metadata: pool.encode(u32::MAX - pc, pc + 1, pc << 16).unwrap(),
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
        let meta = code.metadata().at(pc);
        assert_eq!(code.code()[pc].a as usize, pc);
        assert_eq!(
            [meta.line, meta.hook_line, meta.gc_live],
            [u32::MAX - pc as u32, pc as u32 + 1, (pc as u32) << 16]
        );
    }
}

#[cfg(test)]
#[test]
fn compact_metadata_mutations_preserve_full_values() {
    let mut pool = MetadataPool::default();
    for (line, hook, live) in [
        (0, 0, 0),
        (1, 1, 0xff00ff),
        (42, 37, 0x100),
        (42, 0, 0),
        (0x4000, 0x4000, 0x1f001f),
        (0x7ffff, 0, 0),
        (1 << 29, 1 << 29, u32::MAX),
        (u32::MAX, 0, 0),
        (u32::MAX - 1, u32::MAX, 0xffff),
    ] {
        let old = pool.encode(line, hook, live).unwrap();
        for new_hook in [0, line, 9, u32::MAX] {
            let (new, previous) = pool.replace_hook(old, new_hook).unwrap();
            assert_eq!(previous, hook != 0);
            let m = new.at(&pool.extra);
            assert_eq!((m.line, m.hook_line, m.gc_live), (line, new_hook, live));
        }
        for new_line in [0, line, 9, u32::MAX] {
            let m = pool.replace_line(old, new_line).unwrap().at(&pool.extra);
            assert_eq!((m.line, m.hook_line, m.gc_live), (new_line, hook, live));
        }
        for after in [0, 0x1f, 0x20, 0xff, 0x100, u16::MAX] {
            let m = pool.replace_after(old, after).unwrap().at(&pool.extra);
            assert_eq!(
                (m.line, m.hook_line, m.gc_live),
                (line, hook, (live & 0xffff) | (u32::from(after) << 16))
            );
        }
        let m = pool.without_hook(old).unwrap().at(&pool.extra);
        assert_eq!((m.line, m.hook_line, m.gc_live), (line, 0, live));
    }
}

#[cfg(test)]
#[test]
fn reline_template_keeps_maps_across_line_encoding_classes() {
    let mut pool = MetadataPool::default();
    for live in [0, 0x1f001f, 0x200020, 0xff00ff, u32::MAX] {
        for old_line in [1, 0x1fff, 0x2000, 0x4000, 0xfffff, u32::MAX] {
            let old = pool.encode(old_line, old_line, live).unwrap();
            for line in [
                0,
                0x1fff,
                0x2000,
                0x3fff,
                0x4000,
                0x7ffff,
                0x80000,
                0xfffff,
                0x100000,
                u32::MAX,
            ] {
                let new = pool.reline_visible(old, line).unwrap().at(&pool.extra);
                assert_eq!((new.line, new.hook_line, new.gc_live), (line, line, live));
            }
        }
    }
}

#[cfg(test)]
#[test]
fn compact_initial_map_layout_boundaries() {
    let mut pool = MetadataPool::default();
    for line in [0, 1, 0x1fff, 0x2000, 0xfffff, 0x100000, u32::MAX] {
        for before in [0, 31, 32, 255, 256, u16::MAX] {
            for after in [0, 31, 32, 255, 256, u16::MAX] {
                for hook in [false, true] {
                    let m = pool.initial(line, hook, before, after).unwrap();
                    let live = u32::from(before) | (u32::from(after) << 16);
                    assert_eq!(pool.live(m), live);
                    assert_eq!(pool.line(m), line);
                    assert_eq!(pool.hook(m), if hook { line } else { 0 });
                    assert_eq!(m.narrow(), line <= 0xfffff && (before | after) <= 31);
                    assert_eq!(
                        m.extended(),
                        !m.narrow() && line <= 0x1fff && (before | after) <= 255
                    );
                }
            }
        }
    }
}
