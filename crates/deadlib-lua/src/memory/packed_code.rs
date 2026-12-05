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

#[derive(Clone, Default)]
pub(crate) struct PackedCode {
    words: Vec<Word>,
    count: usize,
    #[cfg(test)]
    missing_metadata: bool,
}

impl PackedCode {
    const WORDS_PER_CODE: usize = size_of::<Instruction>() / size_of::<Word>();
    const WORDS_PER_INSTRUCTION: usize =
        (size_of::<Instruction>() + size_of::<InstructionMetadata>()) / size_of::<Word>();

    pub(crate) fn byte_count(count: usize) -> Option<usize> {
        count.checked_mul(Self::WORDS_PER_INSTRUCTION * size_of::<Word>())
    }

    fn reserve(&mut self, count: usize) -> Result<usize, Error> {
        let words = count
            .checked_mul(Self::WORDS_PER_INSTRUCTION)
            .ok_or_else(Error::memory)?;
        if words > self.words.capacity() {
            self.words = fallible::with_capacity(words)?;
        }
        self.count = 0;
        #[cfg(test)]
        {
            self.missing_metadata = false;
        }
        Ok(words)
    }

    pub(crate) fn try_write(
        &mut self,
        count: usize,
        emit: impl FnMut(usize) -> Result<(Instruction, InstructionMetadata), Error>,
    ) -> Result<(), Error> {
        let words = self.reserve(count)?;
        // SAFETY: reserve covers this aligned range. Word can represent
        // uninitialized bytes before the instructions are written.
        let storage = unsafe { slice::from_raw_parts_mut(self.words.as_mut_ptr(), words) };
        Self::write_columns(storage, count, emit)?;
        // SAFETY: write_columns initialized the instruction and metadata ranges.
        unsafe { self.words.set_len(words) };
        self.count = count;
        Ok(())
    }

    fn write_columns(
        words: &mut [Word],
        count: usize,
        mut emit: impl FnMut(usize) -> Result<(Instruction, InstructionMetadata), Error>,
    ) -> Result<(), Error> {
        let bytes = Self::byte_count(count).ok_or_else(Error::memory)?;
        let words = &mut words[..bytes / size_of::<Word>()];
        // SAFETY: the block covers both adjacent arrays with the required
        // alignment. Instruction and metadata values are Copy, so a failed
        // emit cannot leak values.
        unsafe {
            let instructions = words.as_mut_ptr().cast::<Instruction>();
            let metadata = instructions.add(count).cast::<InstructionMetadata>();
            for pc in 0..count {
                let (instruction, line) = emit(pc)?;
                instructions.add(pc).write(instruction);
                metadata.add(pc).write(line);
            }
        }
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
        mut emit: impl FnMut(&[T], usize) -> Result<(Instruction, InstructionMetadata), Error>,
        store_metadata: impl Fn(&mut T, InstructionMetadata),
        read_metadata: impl Fn(&T) -> InstructionMetadata,
    ) -> Result<(), Error> {
        const {
            assert!(size_of::<T>() == size_of::<Instruction>() + size_of::<InstructionMetadata>());
            assert!(align_of::<T>() == align_of::<Word>());
        }
        let count = records.len();
        let code_words = count * Self::WORDS_PER_CODE;
        let scratch = &mut scratch[..code_words];
        for pc in 0..count {
            let (instruction, metadata) = emit(records, pc)?;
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
        let words = count * Self::WORDS_PER_INSTRUCTION;
        // SAFETY: both representations have the same size and alignment,
        // records need no drop, and no references to those records escape.
        unsafe {
            let mut storage = Vec::from_raw_parts(
                data.cast::<Word>(),
                0,
                capacity * Self::WORDS_PER_INSTRUCTION,
            );
            let start = storage.as_mut_ptr();
            let metadata = start.add(code_words).cast::<InstructionMetadata>();
            // The destination is at or after the end of the earlier records.
            // Visit in reverse so each complete record is still initialized.
            for pc in (0..count).rev() {
                let value = read_metadata(&*start.cast::<T>().add(pc));
                metadata.add(pc).write(value);
            }
            start.copy_from_nonoverlapping(scratch.as_ptr(), code_words);
            storage.set_len(words);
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
        let count = instructions.len();
        assert_eq!(count, metadata.len());
        let words = self.reserve(count)?;
        // SAFETY: reservation covers two adjacent, aligned ranges, both
        // disjoint from the two slices borrowed by the caller.
        unsafe {
            let code = self.words.as_mut_ptr().cast::<Instruction>();
            code.copy_from_nonoverlapping(instructions.as_ptr(), count);
            code.add(count)
                .cast::<InstructionMetadata>()
                .copy_from_nonoverlapping(metadata.as_ptr(), count);
            self.words.set_len(words);
        }
        self.count = count;
        Ok(())
    }

    #[inline]
    pub(crate) fn code(&self) -> &[Instruction] {
        // SAFETY: count changes only after every instruction is initialized.
        unsafe { slice::from_raw_parts(self.words.as_ptr().cast(), self.count) }
    }

    #[inline]
    pub(crate) fn metadata(&self) -> &[InstructionMetadata] {
        #[cfg(test)]
        if self.missing_metadata {
            return &[];
        }
        // SAFETY: count describes both initialized arrays. The metadata starts
        // at the end of the instruction array in the same allocation.
        unsafe {
            let code = self.words.as_ptr().cast::<Instruction>();
            slice::from_raw_parts(code.add(self.count).cast(), self.count)
        }
    }

    pub(crate) fn metadata_mut(&mut self) -> &mut [InstructionMetadata] {
        // SAFETY: the exclusive borrow covers both arrays and the metadata is
        // initialized. Derive the pointer from the full allocation.
        unsafe {
            let code = self.words.as_mut_ptr().cast::<Instruction>();
            slice::from_raw_parts_mut(code.add(self.count).cast(), self.count)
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
