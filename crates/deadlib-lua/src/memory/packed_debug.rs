use super::fallible;
use crate::{
    Error,
    bytecode::{DebugCall, DebugLocal, DebugName, DebugNames, WideNameRange},
};
use std::{fmt, mem::MaybeUninit, ptr, slice};

type Word = MaybeUninit<u32>;

// The record arrays precede the active lines and byte pools. Each record
// leaves the next array suitably aligned without padding.
const _: () = {
    assert!(align_of::<WideNameRange>() <= align_of::<Word>());
    assert!(align_of::<DebugName>() <= align_of::<u32>());
    assert!(align_of::<DebugLocal>() <= align_of::<u32>());
    assert!(align_of::<DebugCall>() == align_of::<Word>());
    assert!(size_of::<DebugCall>() % size_of::<Word>() == 0);
    assert!(size_of::<DebugLocal>() >= align_of::<DebugCall>());
    assert!(align_of::<u32>() <= align_of::<Word>());
    assert!(size_of::<WideNameRange>() % align_of::<u32>() == 0);
    assert!(size_of::<DebugName>() % align_of::<u32>() == 0);
    assert!(size_of::<DebugLocal>() % align_of::<u32>() == 0);
    assert!(size_of::<DebugCall>() % align_of::<u32>() == 0);
    // The packed block contains no separately owned records.
    assert!(!std::mem::needs_drop::<WideNameRange>());
    assert!(!std::mem::needs_drop::<DebugName>());
    assert!(!std::mem::needs_drop::<DebugLocal>());
    assert!(!std::mem::needs_drop::<DebugCall>());
};

const WIDE_NAMES: usize = 0;
const UPVALUES: usize = 1;
const LOCALS: usize = 2;
const CALLS: usize = 3;
const LINES: usize = 4;
const NAMES: usize = 5;
const TEMPORARIES: usize = 6;

#[derive(Clone)]
enum Ends {
    Narrow([u16; 7]),
    Wide(Box<[usize; 7]>),
}

impl Default for Ends {
    fn default() -> Self {
        Self::Narrow([0; 7])
    }
}

impl Ends {
    fn try_new(ends: [usize; 7]) -> Result<Self, Error> {
        // All sections are ordered, so the last end bounds every offset.
        if ends[TEMPORARIES] <= u16::MAX as usize {
            Ok(Self::Narrow(ends.map(|end| end as u16)))
        } else {
            Ok(Self::Wide(fallible::boxed(ends)?))
        }
    }

    #[inline]
    fn get(&self, section: usize) -> usize {
        match self {
            Self::Narrow(ends) => ends[section] as usize,
            Self::Wide(ends) => ends[section],
        }
    }

    fn heap_bytes(&self) -> usize {
        match self {
            Self::Narrow(_) => 0,
            Self::Wide(ends) => size_of_val(ends.as_ref()),
        }
    }
}

pub(crate) enum ActiveLines<'a> {
    Slice(&'a [u32]),
    Mask256 { first: u32, bits: [u64; 4] },
}

impl ActiveLines<'_> {
    fn len(&self) -> usize {
        match self {
            Self::Slice(lines) => lines.len(),
            Self::Mask256 { bits, .. } => {
                (bits[0].count_ones()
                    + bits[1].count_ones()
                    + bits[2].count_ones()
                    + bits[3].count_ones()) as usize
            }
        }
    }
}

/// Source records can be owned or attached to a synchronous compilation
/// workspace. Only an owned allocation can become the published block.
pub(crate) trait DebugRecords<T: Copy>: std::ops::Deref<Target = [T]> {
    fn allocation_capacity(&self) -> usize;
    fn clear_records(&mut self);
    fn take_reserving(&mut self, capacity: usize) -> Result<Vec<T>, Error>;
}
impl<T: Copy> DebugRecords<T> for Vec<T> {
    fn allocation_capacity(&self) -> usize {
        self.capacity()
    }
    fn clear_records(&mut self) {
        self.clear();
    }
    fn take_reserving(&mut self, capacity: usize) -> Result<Vec<T>, Error> {
        fallible::reserve_exact(self, capacity)?;
        Ok(std::mem::take(self))
    }
}
impl<T: Copy> DebugRecords<T> for super::AstBuffer<T> {
    fn allocation_capacity(&self) -> usize {
        self.allocated_capacity()
    }
    fn clear_records(&mut self) {
        self.clear();
    }
    fn take_reserving(&mut self, capacity: usize) -> Result<Vec<T>, Error> {
        self.try_take_owned_reserving(capacity)
    }
}

/// Debug records and byte pools published together from reusable compiler buffers.
#[derive(Default)]
pub(crate) struct PackedDebug {
    // Keep the Vec empty. Its capacity owns the storage, and the offsets
    // identify the initialized records within it.
    words: Vec<Word>,
    ends: Ends,
}

impl PackedDebug {
    // Reuse the retired instruction scratch for a bounded set of source lines.
    // A sparse line range keeps the ordinary sort without touching the scratch.
    #[cold]
    #[inline(never)]
    pub(crate) fn sort_dense_lines(lines: &mut Vec<u32>, scratch: &mut [MaybeUninit<u32>]) -> bool {
        if lines.len() < 1024 {
            return false;
        }
        let (min, max) = lines.iter().fold((u32::MAX, 0), |(min, max), &line| {
            (min.min(line), max.max(line))
        });
        let words = ((max - min) / 32) as usize + 1;
        if words > lines.len() / 4 || words > scratch.len() {
            return false;
        }
        let bits = &mut scratch[..words];
        bits.fill(MaybeUninit::new(0));
        // SAFETY: every word was initialized above, and the original view is
        // exclusively borrowed until this typed view is retired.
        let bits = unsafe { slice::from_raw_parts_mut(bits.as_mut_ptr().cast::<u32>(), words) };
        for &line in lines.iter() {
            let offset = line - min;
            bits[(offset / 32) as usize] |= 1 << (offset % 32);
        }
        let mut count = 0;
        for (index, &word) in bits.iter().enumerate() {
            let first = min + index as u32 * 32;
            let mut word = word;
            while word != 0 {
                lines[count] = first + word.trailing_zeros();
                count += 1;
                word &= word - 1;
            }
        }
        lines.truncate(count);
        true
    }

    pub(crate) fn try_replace(
        &mut self,
        upvalues: &mut Vec<DebugName>,
        locals: &mut Vec<DebugLocal>,
        calls: &mut Vec<DebugCall>,
        lines: &[u32],
        names: &DebugNames,
        temporaries: &[u8],
    ) -> Result<(), Error> {
        self.try_replace_with_lines(
            upvalues,
            locals,
            calls,
            ActiveLines::Slice(lines),
            names,
            temporaries,
        )
    }

    pub(crate) fn try_replace_with_lines(
        &mut self,
        upvalues: &mut Vec<DebugName>,
        locals: &mut Vec<DebugLocal>,
        calls: &mut Vec<DebugCall>,
        lines: ActiveLines<'_>,
        names: &DebugNames,
        temporaries: &[u8],
    ) -> Result<(), Error> {
        self.try_replace_with_lines_reusing_calls(
            upvalues,
            locals,
            calls,
            lines,
            names,
            temporaries,
            false,
        )
    }

    #[inline(never)]
    pub(crate) fn try_replace_with_lines_reusing_calls(
        &mut self,
        upvalues: &mut Vec<DebugName>,
        locals: &mut impl DebugRecords<DebugLocal>,
        calls: &mut impl DebugRecords<DebugCall>,
        lines: ActiveLines<'_>,
        names: &DebugNames,
        temporaries: &[u8],
        transfer_calls: bool,
    ) -> Result<(), Error> {
        fn end<T>(start: usize, count: usize) -> Result<usize, Error> {
            count
                .checked_mul(size_of::<T>())
                .and_then(|bytes| start.checked_add(bytes))
                .ok_or_else(Error::memory)
        }

        let wide_end = end::<WideNameRange>(0, names.wide.len())?;
        let upvalue_end = end::<DebugName>(wide_end, upvalues.len())?;
        let local_end = end::<DebugLocal>(upvalue_end, locals.len())?;
        let call_end = end::<DebugCall>(local_end, calls.len())?;
        let line_end = end::<u32>(call_end, lines.len())?;
        let name_end = end::<u8>(line_end, names.bytes.len())?;
        let temporary_end = end::<u8>(name_end, temporaries.len())?;
        let ends = Ends::try_new([
            wide_end,
            upvalue_end,
            local_end,
            call_end,
            line_end,
            name_end,
            temporary_end,
        ])?;
        let capacity = temporary_end.div_ceil(size_of::<Word>());
        let mut transferred = false;
        if capacity > self.words.capacity() {
            let call_bytes = calls.allocation_capacity() * size_of::<DebugCall>();
            if transfer_calls
                && calls.len() >= 32
                && call_bytes >= temporary_end / 2
                && call_bytes <= temporary_end.saturating_mul(2)
            {
                let needed = temporary_end.div_ceil(size_of::<DebugCall>());
                let (data, len, capacity) = calls.take_reserving(needed)?.into_raw_parts();
                assert!(capacity >= needed);
                // SAFETY: both allocation types have the same alignment and
                // an exact size ratio, and DebugCall has no drop glue. Move
                // the existing initialized calls into their final aligned
                // interval, allowing overlap with the original prefix.
                unsafe {
                    ptr::copy(
                        data,
                        data.cast::<u8>().add(local_end).cast::<DebugCall>(),
                        len,
                    );
                    self.words = Vec::from_raw_parts(
                        data.cast::<Word>(),
                        0,
                        capacity * size_of::<DebugCall>() / size_of::<Word>(),
                    );
                }
                transferred = true;
            } else {
                self.words = fallible::with_capacity(capacity)?;
            }
        }

        let base = self.words.as_mut_ptr().cast::<u8>();
        // SAFETY: checked lengths and the reserved capacity cover all six
        // disjoint ranges. The record and line ranges satisfy their alignments.
        // The buffers are borrowed separately from this allocation. Moving
        // their records leaves the scratch allocations empty and reusable.
        unsafe {
            ptr::copy_nonoverlapping(names.wide.as_ptr(), base.cast(), names.wide.len());
            Self::move_records(upvalues, base.add(wide_end).cast());
            Self::move_records(locals, base.add(upvalue_end).cast());
            if !transferred {
                Self::move_records(calls, base.add(local_end).cast());
            }
            let mut line = base.add(call_end).cast::<u32>();
            match lines {
                ActiveLines::Slice(lines) => {
                    ptr::copy_nonoverlapping(lines.as_ptr(), line, lines.len());
                }
                ActiveLines::Mask256 { first, bits } => {
                    for (word, mut bits) in bits.into_iter().enumerate() {
                        let base = first.wrapping_add((word as u32) * 64);
                        while bits != 0 {
                            line.write(base.wrapping_add(bits.trailing_zeros()));
                            line = line.add(1);
                            bits &= bits - 1;
                        }
                    }
                }
            }
            ptr::copy_nonoverlapping(names.bytes.as_ptr(), base.add(line_end), names.bytes.len());
            ptr::copy_nonoverlapping(temporaries.as_ptr(), base.add(name_end), temporaries.len());
        }
        self.ends = ends;
        Ok(())
    }

    /// `output` must cover `source.len()` aligned, uninitialized records.
    unsafe fn move_records<T: Copy>(source: &mut impl DebugRecords<T>, output: *mut T) {
        // SAFETY: the caller supplies disjoint storage. Clearing the source
        // length transfers ownership of every copied record.
        unsafe {
            ptr::copy_nonoverlapping(source.as_ptr(), output, source.len());
            source.clear_records();
        }
    }

    pub(crate) fn upvalues(&self) -> &[DebugName] {
        self.view(self.ends.get(WIDE_NAMES), self.ends.get(UPVALUES))
    }

    pub(crate) fn wide_names(&self) -> &[WideNameRange] {
        self.view(0, self.ends.get(WIDE_NAMES))
    }

    pub(crate) fn locals(&self) -> &[DebugLocal] {
        self.view(self.ends.get(UPVALUES), self.ends.get(LOCALS))
    }

    pub(crate) fn calls(&self) -> &[DebugCall] {
        self.view(self.ends.get(LOCALS), self.ends.get(CALLS))
    }

    pub(crate) fn active_lines(&self) -> &[u32] {
        self.view(self.ends.get(CALLS), self.ends.get(LINES))
    }

    pub(crate) fn active_lines_mut(&mut self) -> &mut [u32] {
        let (start, end) = (self.ends.get(CALLS), self.ends.get(LINES));
        self.view_mut(start, end)
    }

    pub(crate) fn names(&self) -> &[u8] {
        self.view(self.ends.get(LINES), self.ends.get(NAMES))
    }

    pub(crate) fn temporaries(&self) -> &[u8] {
        self.view(self.ends.get(NAMES), self.ends.get(TEMPORARIES))
    }

    fn view<T>(&self, start: usize, end: usize) -> &[T] {
        // SAFETY: the accessors supply the exact boundaries of a range of T
        // initialized by try_replace, or an aligned empty range.
        unsafe {
            let base = self.words.as_ptr().cast::<u8>();
            slice::from_raw_parts(base.add(start).cast(), (end - start) / size_of::<T>())
        }
    }

    fn view_mut<T>(&mut self, start: usize, end: usize) -> &mut [T] {
        // SAFETY: as with view, callers select the initialized range of T.
        // The exclusive borrow rules out outstanding references to it.
        unsafe {
            let base = self.words.as_mut_ptr().cast::<u8>();
            slice::from_raw_parts_mut(base.add(start).cast(), (end - start) / size_of::<T>())
        }
    }

    pub(crate) fn heap_bytes(&self) -> usize {
        self.words.capacity() * size_of::<Word>() + self.ends.heap_bytes()
    }

    #[cfg(test)]
    pub(crate) fn locals_mut(&mut self) -> &mut [DebugLocal] {
        let (start, end) = (self.ends.get(UPVALUES), self.ends.get(LOCALS));
        self.view_mut(start, end)
    }

    #[cfg(test)]
    pub(crate) fn calls_mut(&mut self) -> &mut [DebugCall] {
        let (start, end) = (self.ends.get(LOCALS), self.ends.get(CALLS));
        self.view_mut(start, end)
    }
}

impl Clone for PackedDebug {
    fn clone(&self) -> Self {
        let count = self.ends.get(TEMPORARIES).div_ceil(size_of::<Word>());
        let mut words = Vec::with_capacity(count);
        // SAFETY: every record contains only offsets or other scalar values.
        // Both allocations cover count words; MaybeUninit permits copying
        // the uninitialized alignment padding along with the records.
        unsafe { ptr::copy_nonoverlapping(self.words.as_ptr(), words.as_mut_ptr(), count) };
        Self {
            words,
            ends: self.ends.clone(),
        }
    }
}

impl fmt::Debug for PackedDebug {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("PackedDebug")
            .field("upvalues", &self.upvalues())
            .field("locals", &self.locals())
            .field("calls", &self.calls())
            .field("active_lines", &self.active_lines())
            .field("names", &self.names())
            .field("temporaries", &self.temporaries())
            .finish()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bytecode::NameKind;

    #[cfg(target_pointer_width = "64")]
    #[test]
    fn debug_section_offsets_use_the_wide_layout_when_needed() {
        for last in [
            u16::MAX as usize,
            u16::MAX as usize + 1,
            u32::MAX as usize,
            u32::MAX as usize + 1,
        ] {
            let expected = [0, 0, 12, 24, 48, last, last];
            let ends = Ends::try_new(expected).unwrap();
            for (section, end) in expected.into_iter().enumerate() {
                assert_eq!(ends.get(section), end);
            }
            assert_eq!(
                ends.heap_bytes(),
                if last > u16::MAX as usize {
                    size_of::<[usize; 7]>()
                } else {
                    0
                }
            );
        }
    }

    #[test]
    fn call_workspace_becomes_the_aligned_debug_block() {
        // Exercise both transferring existing capacity and growing it first.
        for initial_capacity in [64, 128] {
            let mut names = DebugNames::default();
            let name = DebugName::store(&mut names, b"call").unwrap();
            let mut calls = Vec::with_capacity(initial_capacity);
            for pc in 1..=64 {
                calls.push(DebugCall::new(pc, name, NameKind::Local, 0..1).unwrap());
            }
            let original = calls.as_ptr().cast::<Word>();
            let mut locals = vec![DebugLocal {
                name,
                start: 0,
                end: 65,
                register: 0,
            }];
            let mut upvalues = vec![name];
            let mut packed = PackedDebug::default();
            packed
                .try_replace_with_lines_reusing_calls(
                    &mut upvalues,
                    &mut locals,
                    &mut calls,
                    ActiveLines::Slice(&[1, 2]),
                    &names,
                    &[0],
                    true,
                )
                .unwrap();
            if initial_capacity == 128 {
                assert_eq!(packed.words.as_ptr(), original);
            }
            assert_eq!(calls.capacity(), 0);
            assert_eq!(packed.locals().len(), 1);
            assert_eq!(packed.calls().len(), 64);
            for (index, call) in packed.calls().iter().enumerate() {
                assert_eq!(call.pc, index as u32 + 1);
                assert_eq!(call.name.bytes(&packed), Some(&b"call"[..]));
                assert_eq!(call.temporary_range(), Some(0..1));
            }
            let cloned = packed.clone();
            assert_eq!(cloned.calls()[63].pc, 64);
            assert_eq!(cloned.locals()[0].register, 0);
            assert_eq!(cloned.temporaries(), &[0]);
        }
    }

    #[test]
    fn packed_records_keep_name_offsets_across_clone_and_reuse() {
        let mut names = DebugNames {
            bytes: b"name".to_vec(),
            ..DebugNames::default()
        };
        let mut upvalues = vec![DebugName::store(&mut names, b"upvalue").unwrap()];
        let mut locals = vec![DebugLocal {
            name: DebugName::store(&mut names, b"local").unwrap(),
            start: 0,
            end: 1,
            register: 0,
        }];
        let mut calls = vec![
            DebugCall::new(
                1,
                DebugName::store(&mut names, b"call").unwrap(),
                NameKind::Local,
                0..2,
            )
            .unwrap(),
        ];
        let mut packed = PackedDebug::default();
        packed
            .try_replace(
                &mut upvalues,
                &mut locals,
                &mut calls,
                &[3, 17],
                &names,
                &[1, 2],
            )
            .unwrap();
        assert!(upvalues.is_empty() && locals.is_empty() && calls.is_empty());
        let copy = packed.clone();
        let capacity = packed.heap_bytes();
        packed
            .try_replace_with_lines(
                &mut upvalues,
                &mut locals,
                &mut calls,
                ActiveLines::Mask256 {
                    first: 3,
                    bits: [(1 << 6) | (1 << 17), 0, 0, 0],
                },
                &DebugNames {
                    bytes: b"other".to_vec(),
                    ..DebugNames::default()
                },
                &[],
            )
            .unwrap();
        assert_eq!(packed.heap_bytes(), capacity);
        assert!(
            packed.upvalues().is_empty() && packed.locals().is_empty() && packed.calls().is_empty()
        );
        assert_eq!(packed.names(), b"other");
        assert!(packed.temporaries().is_empty());
        for (name, expected) in [
            (&copy.upvalues()[0], &b"upvalue"[..]),
            (&copy.locals()[0].name, &b"local"[..]),
            (&copy.calls()[0].name, &b"call"[..]),
        ] {
            assert_eq!(name.bytes(&copy), Some(expected));
        }
        assert_eq!(packed.active_lines(), [9, 20]);
        assert_eq!(copy.active_lines(), [3, 17]);
        assert_eq!(copy.names(), names.bytes);
        assert_eq!(copy.temporaries(), [1, 2]);
    }
}

#[cfg(target_pointer_width = "64")]
const _: () = assert!(size_of::<Ends>() == 16);

#[cfg(test)]
#[test]
fn narrow_debug_ends_retain_large_offsets() {
    for end in [0, u16::MAX as usize, u16::MAX as usize + 1, usize::MAX] {
        let values = [
            0,
            1.min(end),
            2.min(end),
            3.min(end),
            4.min(end),
            5.min(end),
            end,
        ];
        let ends = Ends::try_new(values).unwrap();
        assert_eq!(matches!(ends, Ends::Narrow(_)), end <= u16::MAX as usize);
        for (i, value) in values.into_iter().enumerate() {
            assert_eq!(ends.get(i), value);
        }
    }
}

#[cfg(test)]
#[test]
fn scoped_debug_records_publish_without_exposing_the_workspace() {
    use crate::bytecode::NameKind;
    let mut call_workspace = [const { MaybeUninit::<DebugCall>::uninit() }; 32];
    let mut local_workspace = [const { MaybeUninit::<DebugLocal>::uninit() }; 2];
    let mut calls = super::AstBuffer::default();
    let mut locals = super::AstBuffer::default();
    // SAFETY: both exclusive workspaces outlive the local lists.
    unsafe {
        calls.attach(
            std::ptr::NonNull::new(call_workspace.as_mut_ptr().cast()).unwrap(),
            call_workspace.len(),
        );
        locals.attach(
            std::ptr::NonNull::new(local_workspace.as_mut_ptr().cast()).unwrap(),
            local_workspace.len(),
        );
    }
    let mut names = DebugNames::default();
    let name = DebugName::store(&mut names, b"test").unwrap();
    for pc in 0..32 {
        calls
            .try_push(DebugCall::new(pc, name, NameKind::Local, 0..0).unwrap())
            .unwrap();
    }
    locals
        .try_push(DebugLocal {
            name,
            start: 0,
            end: 32,
            register: 0,
        })
        .unwrap();
    let mut packed = PackedDebug::default();
    packed
        .try_replace_with_lines_reusing_calls(
            &mut Vec::new(),
            &mut locals,
            &mut calls,
            ActiveLines::Slice(&[]),
            &names,
            &[],
            true,
        )
        .unwrap();
    assert!(calls.is_empty() && locals.is_empty());
    assert_eq!(calls.allocated_capacity(), 0);
    assert_eq!(locals.allocated_capacity(), 0);
    calls.detach();
    locals.detach();
    assert_eq!(packed.calls().len(), 32);
    assert_eq!(packed.calls()[31].pc, 31);
    assert_eq!(packed.locals()[0].name.bytes(&packed), Some(&b"test"[..]));
}
