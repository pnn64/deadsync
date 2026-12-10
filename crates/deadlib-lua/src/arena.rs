//! Reusable flat object storage with generation-checked external identities.
use crate::Error;
use crate::memory::{Buffer, Memory};
use std::ops::{Index, IndexMut};

// Objects stay in flat, movable storage. Only opaque pointer identities need
// fixed addresses; pages keep those addresses stable without one allocation per
// object. Pages cover reserved slots and are reused with the arena's free list.
const IDENTITY_PAGE: usize = 64;

#[derive(Debug)]
struct Identities {
    pages: Buffer<Buffer<usize>>,
}
impl Identities {
    fn reserve(&mut self, slots: usize) -> Result<(), Error> {
        let pages = slots.div_ceil(IDENTITY_PAGE);
        if pages <= self.pages.len() {
            return Ok(());
        }
        self.pages.try_reserve(pages - self.pages.len())?;
        while self.pages.len() < pages {
            let mut page = Buffer::new_in(self.pages.memory().clone());
            page.try_reserve_exact(IDENTITY_PAGE)?;
            page.resize(IDENTITY_PAGE, 0);
            self.pages.push(page);
        }
        Ok(())
    }
    fn pointer(&self, slot: usize) -> usize {
        &self.pages[slot / IDENTITY_PAGE][slot % IDENTITY_PAGE] as *const usize as usize
    }
    fn storage_bytes(&self) -> usize {
        self.pages.capacity() * size_of::<Buffer<usize>>()
            + self.pages.len() * IDENTITY_PAGE * size_of::<usize>()
    }
}

#[derive(Debug)]
struct DebtCounter {
    allocated: std::sync::atomic::AtomicUsize,
    // This relative checkpoint is updated by the owning VM. Keep it next to
    // allocation debt rather than adding another field to every VM state.
    limit: std::sync::atomic::AtomicUsize,
}
#[derive(Clone, Debug)]
pub(crate) struct AllocationDebt(crate::memory::Shared<DebtCounter>);

impl AllocationDebt {
    pub(crate) fn new(memory: Memory) -> Result<Self, Error> {
        crate::memory::Shared::try_new_in(
            DebtCounter {
                allocated: std::sync::atomic::AtomicUsize::new(0),
                limit: std::sync::atomic::AtomicUsize::new(64 * 1024),
            },
            memory,
        )
        .map(Self)
    }

    #[inline]
    pub(crate) fn get(&self) -> usize {
        self.0.allocated.load(std::sync::atomic::Ordering::Relaxed)
    }

    #[inline]
    pub(crate) fn add(&self, bytes: usize) {
        // Arenas contributing to one counter belong to the same Vm. Only
        // an exclusive borrow of that Vm can update their allocation debt.
        self.0.allocated.store(
            self.get().saturating_add(bytes),
            std::sync::atomic::Ordering::Relaxed,
        );
    }

    #[inline]
    pub(crate) fn limit(&self) -> usize {
        self.0.limit.load(std::sync::atomic::Ordering::Relaxed)
    }
    pub(crate) fn set_limit(&self, limit: usize) {
        self.0
            .limit
            .store(limit, std::sync::atomic::Ordering::Relaxed);
    }
    #[inline]
    pub(crate) fn clear(&self) {
        self.0
            .allocated
            .store(0, std::sync::atomic::Ordering::Relaxed);
    }
}

// Every slot has an occupancy bit beside its collector mark. The two
// columns share one allocation. Looking at either should not fetch the
// (potentially large and cold) Option<T> payload just to test its tag.
#[derive(Clone, Copy, Debug, Default)]
struct LivenessWord {
    occupied: u64,
    marked: u64,
}

#[derive(Debug)]
pub(crate) struct Arena<T> {
    values: Buffer<Option<T>>,
    generations: Buffer<u32>,
    free: Buffer<u32>,
    marks: Buffer<LivenessWord>,
    identities: Option<Identities>,
    live: usize,
    protect_new: bool,
    pub allocated: usize,
    allocation_debt: Option<AllocationDebt>,
}
impl<T> Default for Arena<T> {
    fn default() -> Self {
        Self::new_in(Memory::default())
    }
}
impl<T> Arena<T> {
    pub(crate) fn new_in(memory: Memory) -> Self {
        Self {
            values: Buffer::new_in(memory.clone()),
            generations: Buffer::new_in(memory.clone()),
            free: Buffer::new_in(memory.clone()),
            marks: Buffer::new_in(memory),
            identities: None,
            live: 0,
            protect_new: false,
            allocated: 0,
            allocation_debt: None,
        }
    }
    pub(crate) fn track_allocations(&mut self, debt: &AllocationDebt) {
        assert!(self.allocation_debt.is_none());
        debt.add(self.allocated);
        self.allocation_debt = Some(debt.clone());
    }

    pub(crate) fn memory(&self) -> &Memory {
        self.values.memory()
    }
    pub(crate) fn identified_in(memory: Memory) -> Self {
        let mut arena = Self::new_in(memory.clone());
        arena.identities = Some(Identities {
            pages: Buffer::new_in(memory),
        });
        arena
    }
    /// A live object's opaque identity is prepared before insertion and never
    /// allocates on lookup. Its address may be reused after the object dies.
    pub(crate) fn pointer(&self, key: u64) -> Option<usize> {
        self.get(key)?;
        Some(self.identities.as_ref()?.pointer(index(key)))
    }
}
pub(crate) fn index(key: u64) -> usize {
    key as u32 as usize
}
impl<T> Arena<T> {
    pub(crate) fn has_insertion_space(&self) -> bool {
        !self.free.is_empty()
            || (self.values.len() < u32::MAX as usize
                && self.has_reserved_slots(self.values.len() + 1))
    }

    fn has_reserved_slots(&self, total: usize) -> bool {
        total <= self.values.capacity()
            && total <= self.generations.capacity()
            && total <= self.free.capacity()
            && total.div_ceil(64) <= self.marks.capacity()
            && self
                .identities
                .as_ref()
                .is_none_or(|identities| total.div_ceil(IDENTITY_PAGE) <= identities.pages.len())
    }

    /// Number of immediately insertable elements, without reserving any
    /// of the parallel arena columns or identity pages.
    pub(crate) fn reserved_insertions(&self) -> usize {
        let mut total = self
            .values
            .capacity()
            .min(self.generations.capacity())
            .min(self.free.capacity())
            .min(self.marks.capacity().saturating_mul(64))
            .min(u32::MAX as usize);
        if let Some(identities) = &self.identities {
            total = total.min(identities.pages.len().saturating_mul(IDENTITY_PAGE));
        }
        self.free.len() + total.saturating_sub(self.values.len())
    }

    /// Construct sequence-dependent objects in reserved slots, preserving the
    /// exact ordinary free-list order and every generation. Publication of an
    /// element cannot allocate. A panic in the constructor still accounts for
    /// every earlier completed insertion.
    #[cold]
    pub(crate) fn insert_reserved_chain(
        &mut self,
        count: usize,
        mark_new: bool,
        mut make: impl FnMut(Option<u64>) -> T,
    ) -> Option<u64> {
        assert!(count <= self.reserved_insertions());
        struct Account<'a, T> {
            arena: &'a mut Arena<T>,
            inserted: usize,
        }
        impl<T> Drop for Account<'_, T> {
            fn drop(&mut self) {
                self.arena.live += self.inserted;
                self.arena
                    .note_alloc(self.inserted.saturating_mul(size_of::<T>()));
            }
        }
        let mut batch = Account {
            arena: self,
            inserted: 0,
        };
        let marked = mark_new || batch.arena.protect_new;
        let mut last = None;
        for _ in 0..count.min(batch.arena.free.len()) {
            let value = make(last);
            let slot = batch.arena.free.pop().expect("reserved free slot") as usize;
            batch.arena.values[slot] = Some(value);
            batch.arena.publish_slot(slot, marked);
            last = Some((u64::from(batch.arena.generations[slot]) << 32) | slot as u64);
            batch.inserted += 1;
        }
        while batch.inserted < count {
            let slot = batch.arena.values.len();
            let value = make(last);
            batch.arena.values.push(Some(value));
            batch.arena.generations.push(1);
            if slot.is_multiple_of(64) {
                batch.arena.marks.push(LivenessWord::default());
            }
            batch.arena.publish_slot(slot, marked);
            last = Some((1u64 << 32) | slot as u64);
            batch.inserted += 1;
        }
        last
    }

    pub fn insert(&mut self, value: T) -> u64 {
        self.try_insert(value).expect("allocate Lua arena slot")
    }
    /// Reserve several future insertions without publishing any identities.
    #[inline]
    pub(crate) fn try_reserve(&mut self, additional: usize) -> Result<(), Error> {
        self.reserve_slots::<false, false, false>(additional)
    }

    #[inline]
    pub(crate) fn try_reserve_medium(&mut self, additional: usize) -> Result<(), Error> {
        self.reserve_slots::<false, false, true>(additional)
    }

    pub(crate) fn try_reserve_exact(&mut self, additional: usize) -> Result<(), Error> {
        self.reserve_slots::<true, false, false>(additional)
    }

    #[inline]
    fn reserve_slots<const EXACT: bool, const COMPACT: bool, const MEDIUM: bool>(
        &mut self,
        additional: usize,
    ) -> Result<(), Error> {
        let additional = additional.saturating_sub(self.free.len());
        if additional == 0 {
            return Ok(());
        }
        let total = self
            .values
            .len()
            .checked_add(additional)
            .ok_or_else(Error::memory)?;
        if total > u32::MAX as usize {
            return Err(Error::memory());
        }
        let marks = total.div_ceil(64);
        if self.has_reserved_slots(total) {
            return Ok(());
        }
        self.grow_slots::<EXACT, COMPACT, MEDIUM>(additional, total, marks)
    }

    /// The free list covers every slot, so removing objects never allocates.
    #[cold]
    fn grow_slots<const EXACT: bool, const COMPACT: bool, const MEDIUM: bool>(
        &mut self,
        additional: usize,
        total: usize,
        marks: usize,
    ) -> Result<(), Error> {
        let capacity = self.values.capacity();
        let compact = ((COMPACT && capacity >= 512) || (MEDIUM && (32..256).contains(&capacity)))
            && self.memory().uses_global_allocator();
        // Intern and closure arenas retain their high-water mark across
        // sweeps. Grow their columns together in smaller size classes.
        let total = if compact {
            if total > capacity {
                let next = if capacity < 4096 {
                    // One intermediate capacity limits slack in medium
                    // arenas without repeatedly copying small increments.
                    if capacity.is_power_of_two() {
                        capacity + capacity / 2
                    } else {
                        capacity.next_power_of_two()
                    }
                } else {
                    capacity.saturating_add(capacity / 4).min(u32::MAX as usize)
                };
                total.max(next)
            } else {
                capacity
            }
        } else {
            total
        };
        let additional = if compact {
            total - self.values.len()
        } else {
            additional
        };
        let marks = if compact { total.div_ceil(64) } else { marks };
        let exact = EXACT || compact;
        let before = self.storage_bytes();
        let reserved = (|| {
            self.values.reserve(additional, exact)?;
            self.generations.reserve(additional, exact)?;
            self.free.reserve(total - self.free.len(), exact)?;
            self.marks.reserve(marks - self.marks.len(), exact)?;
            if let Some(identities) = &mut self.identities {
                identities.reserve(total)?;
            }
            Ok(())
        })();
        // A failed reservation can still grow an earlier buffer. Account for
        // that real storage while retaining all logical identities and marks.
        self.note_alloc(self.storage_bytes().saturating_sub(before));
        reserved
    }
    pub fn try_insert(&mut self, value: T) -> Result<u64, Error> {
        self.insert_with_growth::<false>(value)
    }

    pub(crate) fn try_insert_compact(&mut self, value: T) -> Result<u64, Error> {
        self.insert_with_growth::<true>(value)
    }

    #[inline]
    fn insert_with_growth<const COMPACT: bool>(&mut self, value: T) -> Result<u64, Error> {
        let slot = if let Some(slot) = self.free.pop() {
            self.values[slot as usize] = Some(value);
            slot as usize
        } else {
            self.reserve_slots::<false, COMPACT, false>(1)?;
            let slot = self.values.len();
            self.values.push(Some(value));
            self.generations.push(1);
            if slot.is_multiple_of(64) {
                self.marks.push(LivenessWord::default());
            }
            slot
        };
        self.live += 1;
        self.publish_slot(slot, self.protect_new);
        self.note_alloc(std::mem::size_of::<T>());
        Ok((u64::from(self.generations[slot]) << 32) | (slot as u64))
    }
    pub fn key(&self, slot: usize) -> Option<u64> {
        self.values.get(slot)?.as_ref()?;
        Some((u64::from(self.generations[slot]) << 32) | (slot as u64))
    }
    pub fn contains(&self, key: u64) -> bool {
        self.get(key).is_some()
    }
    pub fn get(&self, key: u64) -> Option<&T> {
        let slot = index(key);
        if self.generations.get(slot).copied() != Some((key >> 32) as u32) {
            return None;
        }
        self.values.get(slot)?.as_ref()
    }

    pub(crate) fn distinct_slots_mut(&mut self, first: usize, second: usize) -> (&mut T, &mut T) {
        let [first, second] = self
            .values
            .get_disjoint_mut([first, second])
            .expect("distinct live slots");
        (
            first.as_mut().expect("live slot"),
            second.as_mut().expect("live slot"),
        )
    }
    pub fn remove(&mut self, key: u64) -> Option<T> {
        let slot = index(key);
        if self.generations.get(slot).copied() != Some((key >> 32) as u32) {
            return None;
        }
        self.remove_at(slot)
    }
    fn remove_at(&mut self, slot: usize) -> Option<T> {
        let value = self.values[slot].take()?;
        self.release_slot(slot);
        Some(value)
    }
    #[inline]
    fn publish_slot(&mut self, slot: usize, marked: bool) {
        let word = &mut self.marks[slot / 64];
        let bit = 1u64 << (slot % 64);
        debug_assert_eq!((word.occupied | word.marked) & bit, 0);
        word.occupied |= bit;
        if marked {
            word.marked |= bit;
        }
    }
    fn release_slot(&mut self, slot: usize) {
        let word = &mut self.marks[slot / 64];
        let mask = !(1u64 << (slot % 64));
        word.occupied &= mask;
        word.marked &= mask;
        self.live -= 1;
        // Retire a slot at generation exhaustion rather than alias an old handle.
        if let Some(next) = self.generations[slot].checked_add(1) {
            self.generations[slot] = next;
            self.free.push(slot as u32);
        }
    }
    pub fn get_mut(&mut self, key: u64) -> Option<&mut T> {
        let slot = index(key);
        if self.generations.get(slot).copied() != Some((key >> 32) as u32) {
            return None;
        }
        self.values.get_mut(slot)?.as_mut()
    }
    pub fn mark(&mut self, key: u64) -> bool {
        self.mark_if(index(key), |arena| {
            arena.generations.get(index(key)).copied() == Some((key >> 32) as u32)
        })
    }
    pub(crate) fn mark_slot(&mut self, slot: usize) -> bool {
        self.mark_if(slot, |_| true)
    }
    pub(crate) fn contains_slot(&self, slot: usize) -> bool {
        self.marks
            .get(slot / 64)
            .is_some_and(|word| word.occupied & (1u64 << (slot % 64)) != 0)
    }
    fn mark_if(&mut self, slot: usize, valid_generation: impl FnOnce(&Self) -> bool) -> bool {
        let word = slot / 64;
        let bit = 1u64 << (slot % 64);
        let Some(&old) = self.marks.get(word) else {
            return false;
        };
        if old.occupied & !old.marked & bit == 0 || !valid_generation(self) {
            return false;
        }
        debug_assert!(self.values[slot].is_some());
        self.marks[word].marked = old.marked | bit;
        true
    }
    pub fn marked(&self, key: u64) -> bool {
        let slot = index(key);
        // Only occupied slots have marks.
        self.slot_marked(slot) && self.generations.get(slot).copied() == Some((key >> 32) as u32)
    }
    pub(crate) fn slot_marked(&self, slot: usize) -> bool {
        self.marks
            .get(slot / 64)
            .is_some_and(|word| word.marked & (1u64 << (slot % 64)) != 0)
    }
    pub(crate) fn marked_word(&self, word: usize) -> u64 {
        self.marks[word].marked
    }
    pub(crate) fn marked_count(&self) -> usize {
        self.marks
            .iter()
            .map(|word| word.marked.count_ones() as usize)
            .sum()
    }
    pub(crate) fn marked_keys(&self) -> impl Iterator<Item = u64> + '_ {
        self.marked_slots()
            .map(|slot| (u64::from(self.generations[slot]) << 32) | slot as u64)
    }
    // Removing a value clears its mark, so every returned slot is live.
    pub(crate) fn marked_slots(&self) -> impl Iterator<Item = usize> + '_ {
        self.marked_slots_in_words(0..self.marks.len())
    }
    pub(crate) fn marked_slots_in_words(
        &self,
        words: std::ops::Range<usize>,
    ) -> impl Iterator<Item = usize> + '_ {
        let start = words.start;
        let mut words = self.marks[words].iter().map(|word| word.marked).enumerate();
        let mut base = 0;
        let mut bits: u64 = 0;
        std::iter::from_fn(move || {
            if bits == 0 {
                let (word, nonzero) = words.find(|&(_, bits)| bits != 0)?;
                base = (start + word) * 64;
                bits = nonzero;
            }
            let slot = base + bits.trailing_zeros() as usize;
            bits &= bits - 1;
            Some(slot)
        })
    }
    pub(crate) fn unmarked_values(&self) -> impl Iterator<Item = &T> {
        self.values
            .chunks(64)
            .zip(self.marks.iter())
            .flat_map(|(values, word)| {
                let mut bits = word.occupied & !word.marked;
                std::iter::from_fn(move || {
                    if bits == 0 {
                        return None;
                    }
                    let slot = bits.trailing_zeros() as usize;
                    bits &= bits - 1;
                    Some(values[slot].as_ref().expect("occupied arena slot"))
                })
            })
    }

    pub(crate) fn at_most_marked(&self, mut limit: usize) -> bool {
        let (groups, tail) = self.marks.as_chunks::<4>();
        for &[a, b, c, d] in groups {
            let count = a.marked.count_ones()
                + b.marked.count_ones()
                + c.marked.count_ones()
                + d.marked.count_ones();
            let Some(remaining) = limit.checked_sub(count as usize) else {
                return false;
            };
            limit = remaining;
        }
        for &bits in tail {
            let Some(remaining) = limit.checked_sub(bits.marked.count_ones() as usize) else {
                return false;
            };
            limit = remaining;
        }
        true
    }
    pub(crate) fn has_unmarked(&self) -> bool {
        self.marks
            .iter()
            .any(|word| word.occupied & !word.marked != 0)
    }
    pub fn clear_marks(&mut self) {
        for word in &mut *self.marks {
            word.marked = 0;
        }
    }
    pub fn protect_new(&mut self, enabled: bool) {
        self.protect_new = enabled;
    }
    pub fn preserves_new_references(&self) -> bool {
        self.protect_new
    }
    pub fn preserve_new_reference(&mut self, key: u64) {
        if self.protect_new {
            self.mark(key);
        }
    }
    pub fn sweep_some(&mut self, cursor: &mut usize, budget: usize) -> u64 {
        self.sweep_with(cursor, budget, |_, _| {})
    }
    pub fn sweep_some_cold(&mut self, cursor: &mut usize, budget: usize) -> u64 {
        self.sweep_with_cold(cursor, budget, |_, _| {})
    }
    pub fn sweep_with_cold(
        &mut self,
        cursor: &mut usize,
        budget: usize,
        before_remove: impl FnMut(&mut Self, usize),
    ) -> u64 {
        let end = cursor.saturating_sub(budget);
        let upper = *cursor;
        if self.live == 0 || end == upper {
            *cursor = end;
            return 0;
        }
        if end == 0 && upper == self.values.len() && !self.has_unmarked() {
            *cursor = 0;
            return 0;
        }
        self.sweep_with_cold_slow(cursor, budget, before_remove)
    }
    #[cold]
    #[inline(never)]
    fn sweep_with_cold_slow(
        &mut self,
        cursor: &mut usize,
        budget: usize,
        before_remove: impl FnMut(&mut Self, usize),
    ) -> u64 {
        self.sweep_with(cursor, budget, before_remove)
    }
    pub fn sweep_with(
        &mut self,
        cursor: &mut usize,
        budget: usize,
        mut before_remove: impl FnMut(&mut Self, usize),
    ) -> u64 {
        let end = cursor.saturating_sub(budget);
        let mut upper = *cursor;
        if self.live == 0 || end == upper {
            *cursor = end;
            return 0;
        }
        if end == 0 && upper == self.values.len() {
            if self.live == upper {
                upper = self.dense_unmarked_end(upper);
            } else if self.live <= upper / 2 && !self.has_unmarked() {
                upper = 0;
            }
            if upper == 0 {
                *cursor = 0;
                return 0;
            }
        }
        let mut reclaimed = 0;
        let first_word = end / 64;
        let last_word = (upper - 1) / 64;
        // Only the first and last bitmap words can be partial.
        let mut range = u64::MAX >> (63 - (upper - 1) % 64);
        for word in (first_word..=last_word).rev() {
            if word == first_word {
                range &= u64::MAX << (end % 64);
            }
            let bits = self.marks[word];
            let mut unmarked = bits.occupied & !bits.marked & range;
            range = u64::MAX;
            let word_start = word * 64;
            // Keep descending slot order so slot reuse stays the same.
            while unmarked != 0 {
                let bit = 63 - unmarked.leading_zeros();
                unmarked ^= 1u64 << bit;
                let slot = word_start + bit as usize;
                if self.values[slot].is_some() {
                    before_remove(self, slot);
                    // Sweeping only visits slots whose mark is already clear.
                    // Drop in place instead of copying the object out of the arena.
                    self.release_slot(slot);
                    self.values[slot] = None;
                    reclaimed += 1;
                }
            }
        }
        *cursor = end;
        reclaimed
    }
    fn dense_unmarked_end(&self, len: usize) -> usize {
        let (last, full) = self.marks.split_last().expect("occupied arena bitmap");
        let tail = u64::MAX >> (63 - (len - 1) % 64);
        if last.marked != tail {
            return len;
        }
        // Sweep can start at the first group with an unmarked slot.
        let (head, quads) = full.as_rchunks::<4>();
        if let Some(quad) = quads
            .iter()
            .rposition(|&[a, b, c, d]| a.marked & b.marked & c.marked & d.marked != u64::MAX)
        {
            return (head.len() + (quad + 1) * 4) * 64;
        }
        head.iter()
            .rposition(|word| word.marked != u64::MAX)
            .map_or(0, |word| (word + 1) * 64)
    }
    pub fn len(&self) -> usize {
        self.values.len()
    }
    pub(crate) fn has_free_slots(&self, count: usize) -> bool {
        self.free.len() >= count
    }
    pub fn live_len(&self) -> usize {
        self.live
    }
    pub fn iter(&self) -> impl Iterator<Item = &T> {
        self.values
            .iter()
            .filter_map(Option::as_ref)
            .take(self.live)
    }
    pub fn iter_mut(&mut self) -> impl Iterator<Item = &mut T> {
        self.values.iter_mut().filter_map(Option::as_mut)
    }
    pub fn entries(&self) -> impl Iterator<Item = (usize, &T)> {
        self.values
            .iter()
            .enumerate()
            .filter_map(|(i, v)| v.as_ref().map(|v| (i, v)))
            .take(self.live)
    }
    pub fn storage_bytes(&self) -> usize {
        self.values.capacity() * std::mem::size_of::<Option<T>>()
            + self.generations.capacity() * 4
            + self.free.capacity() * 4
            + self.marks.capacity() * size_of::<LivenessWord>()
            + self
                .identities
                .as_ref()
                .map_or(0, Identities::storage_bytes)
    }
    pub fn note_alloc(&mut self, bytes: usize) {
        self.allocated = self.allocated.saturating_add(bytes);
        if bytes != 0
            && let Some(debt) = &self.allocation_debt
        {
            debt.add(bytes);
        }
    }

    /// Borrow a slot guaranteed to be occupied by VM GC reachability.
    ///
    /// # Safety
    /// `index` must be in bounds and currently occupied.
    #[inline(always)]
    #[allow(unsafe_code)]
    pub(crate) unsafe fn get_live_unchecked(&self, index: usize) -> &T {
        debug_assert!(index < self.values.len());
        debug_assert!(self.marks[index / 64].occupied & (1u64 << (index % 64)) != 0);
        // SAFETY: caller upholds live-slot reachability.
        unsafe { self.values.get_unchecked(index).as_ref().unwrap_unchecked() }
    }

    /// Mutably borrow a slot guaranteed to be occupied by VM GC reachability.
    ///
    /// # Safety
    /// `index` must be in bounds and currently occupied.
    #[inline(always)]
    #[allow(unsafe_code)]
    pub(crate) unsafe fn get_live_unchecked_mut(&mut self, index: usize) -> &mut T {
        debug_assert!(index < self.values.len());
        debug_assert!(self.marks[index / 64].occupied & (1u64 << (index % 64)) != 0);
        // SAFETY: caller upholds live-slot reachability.
        unsafe {
            self.values
                .get_unchecked_mut(index)
                .as_mut()
                .unwrap_unchecked()
        }
    }
}
impl<T> Index<usize> for Arena<T> {
    type Output = T;
    fn index(&self, index: usize) -> &T {
        self.values[index].as_ref().expect("live Lua arena slot")
    }
}
impl<T> IndexMut<usize> for Arena<T> {
    fn index_mut(&mut self, index: usize) -> &mut T {
        self.values[index].as_mut().expect("live Lua arena slot")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn removing_and_reusing_slots_needs_no_allocator_even_during_sweep() {
        let mut arena = Arena::default();
        let keys: Vec<_> = (0..129).map(|n| arena.try_insert(n).unwrap()).collect();
        let ((), stats) = crate::allocation_probe::probe(1, || {
            for &key in &keys {
                arena.remove(key);
            }
            for n in 0..129 {
                arena.try_insert(n).unwrap();
            }
            arena.clear_marks();
            let mut cursor = arena.len();
            arena.sweep_some(&mut cursor, usize::MAX);
        });
        assert_eq!(stats.attempts, 0);
        assert_eq!(arena.live_len(), 0);
        assert!(keys.iter().all(|&key| !arena.contains(key)));
    }
    #[test]
    fn reuse_rejects_stale_handles_and_resets_marks() {
        let mut arena = Arena::default();
        let a = arena.insert(3);
        let b = arena.insert(7);
        assert!(arena.mark(a));
        assert!(!arena.mark(a));
        assert!(arena.marked(a));
        assert!(!arena.marked(b));
        assert_eq!(arena.remove(a), Some(3));
        let c = arena.insert(11);
        assert_eq!(index(a), index(c));
        assert_ne!(a, c);
        assert!(!arena.contains(a));
        assert!(!arena.marked(c));
        assert_eq!(arena.get(c), Some(&11));
        assert_eq!(arena.live_len(), 2);
        assert!(arena.mark(c));
        assert!(!arena.marked(a));
        arena.clear_marks();
        assert!(!arena.marked(b));
    }

    #[test]
    fn bounded_sweeping_preserves_insertions_and_reused_generations() {
        let mut arena = Arena::default();
        let old: Vec<_> = (0..257).map(|n| arena.insert(n)).collect();
        for &key in old.iter().step_by(3) {
            arena.mark(key);
        }
        arena.protect_new(true);
        let mut cursor = arena.len();
        let mut fresh = Vec::new();
        while cursor != 0 {
            let before = cursor;
            arena.sweep_some(&mut cursor, 7);
            assert_eq!(before - cursor, before.min(7));
            let key = arena.insert(1000);
            assert!(arena.marked(key));
            fresh.push(key);
        }
        for (index, &key) in old.iter().enumerate() {
            assert_eq!(arena.contains(key), index % 3 == 0);
        }
        assert!(fresh.iter().all(|&key| arena.get(key) == Some(&1000)));
        arena.protect_new(false);
        arena.clear_marks();
        let mut cursor = arena.len();
        let count = arena.live_len();
        assert_eq!(arena.sweep_some(&mut cursor, usize::MAX), count as u64);
        assert_eq!(arena.live_len(), 0);
    }
}

#[cfg(test)]
#[test]
fn medium_arena_reservations_keep_all_columns_ready() {
    let mut arena = Arena::<u64>::default();
    arena.try_reserve_exact(32).unwrap();
    arena.try_reserve_medium(33).unwrap();
    assert_eq!(arena.values.capacity(), 48);
    assert!(arena.has_reserved_slots(48));
    for value in 0..48 {
        let id = arena.try_insert(value).unwrap();
        assert_eq!(arena.get(id), Some(&value));
    }
    arena.try_reserve_medium(1).unwrap();
    assert_eq!(arena.values.capacity(), 64);
    assert!(arena.has_reserved_slots(64));
}

#[cfg(test)]
#[test]
fn reserved_chain_insertion_keeps_free_order_marks_and_debt() {
    let mut arena = Arena::default();
    let debt = AllocationDebt::new(Memory::default()).unwrap();
    arena.track_allocations(&debt);
    let first = arena.insert(1u64);
    let other = arena.insert(2u64);
    arena.remove(first).unwrap();
    arena.try_reserve(130).unwrap();
    let before = debt.get();
    let tail = arena
        .insert_reserved_chain(130, true, |last| last.unwrap_or(other))
        .unwrap();
    assert_eq!(debt.get() - before, 130 * size_of::<u64>());
    assert_eq!(arena.live_len(), 131);
    assert_eq!(arena.marked_count(), 130);
    let mut id = tail;
    for _ in 0..130 {
        id = *arena.get(id).unwrap();
    }
    assert_eq!(id, other);
    arena.try_reserve(2).unwrap();
    let before = debt.get();
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        arena.insert_reserved_chain(2, false, |last| {
            if last.is_some() {
                panic!("test constructor");
            }
            7
        });
    }));
    assert!(result.is_err());
    assert_eq!(arena.live_len(), 132);
    assert_eq!(debt.get() - before, size_of::<u64>());
}

#[cfg(test)]
#[test]
fn liveness_words_reject_vacant_future_generation_and_keep_sweep_order() {
    let mut a = Arena::default();
    let keys: Vec<_> = (0..145).map(|i| a.insert(i)).collect();
    for &id in keys.iter().step_by(3) {
        assert!(a.mark(id));
    }
    for &id in keys.iter().skip(1).step_by(3) {
        assert!(a.remove(id).is_some());
        assert!(!a.contains_slot(index(id)));
        assert!(!a.mark(id));
        assert!(!a.mark(id + (1u64 << 32)));
        assert!(!a.mark_slot(index(id)));
    }
    assert_eq!(a.marked_count(), 49);
    let expected: Vec<_> = keys
        .iter()
        .enumerate()
        .filter_map(|(i, &id)| (i % 3 == 2).then_some(index(id)))
        .rev()
        .collect();
    let mut actual = Vec::new();
    let mut cursor = a.len();
    a.sweep_with(&mut cursor, usize::MAX, |_, i| actual.push(i));
    assert_eq!(actual, expected);
    assert!(!a.has_unmarked());
    a.clear_marks();
    assert_eq!(a.unmarked_values().count(), 49);
    let reused = a.insert(1234);
    assert!(a.mark(reused));
}
