//! Dense hash table with borrowed lookups.
//!
//! Buckets contain a hash fingerprint and one-based dense record index.
//! Linear probing uses a bounded load factor. Records are kept contiguous:
//! iteration, cloning and moving values do not scan unoccupied buckets.
//! Rebuilding the index uses cached hashes, never user Hash/Eq callbacks.
use alloc::vec::Vec;
use core::{
    borrow::Borrow,
    fmt,
    hash::{BuildHasher, Hash},
    iter::FusedIterator,
    mem,
    ops::Index,
    slice,
};

/// A borrowed key which hashes equivalently to an owned key.
pub trait Equivalent<K: ?Sized> {
    fn equivalent(&self, key: &K) -> bool;
}
impl<Q: Eq + ?Sized, K: Borrow<Q> + ?Sized> Equivalent<K> for Q {
    #[inline]
    fn equivalent(&self, key: &K) -> bool {
        self == key.borrow()
    }
}

#[derive(Clone)]
struct Record<K, V> {
    hash: u32,
    key: K,
    value: V,
}

/// A dense, dependency-free hash map. The caller chooses the hash builder.
/// Iteration order is unspecified and may change after removal.
#[derive(Clone)]
pub struct HashMap<K, V, S> {
    entries: Vec<Record<K, V>>,
    slots: Vec<u64>,
    hasher: S,
}

#[inline]
fn slot_word(hash: u32, index: usize) -> u64 {
    (u64::from(hash) << 32) | (index as u64 + 1)
}
#[inline]
fn slot_hash(slot: u64) -> u32 {
    (slot >> 32) as u32
}
#[inline]
fn slot_index(slot: u64) -> usize {
    (slot as u32 - 1) as usize
}
#[inline]
const fn load_limit(buckets: usize) -> usize {
    buckets - buckets / 4
}
fn bucket_count(capacity: usize) -> usize {
    if capacity == 0 {
        return 0;
    }
    // One-based indices fit the low 32 bits, and a vacant slot must exist.
    assert!(capacity <= (1usize << 30), "hash map capacity overflow");
    let count = capacity.max(4).next_power_of_two();
    if capacity > load_limit(count) {
        count * 2
    } else {
        count
    }
}

impl<K, V, S> HashMap<K, V, S> {
    pub const fn with_hasher(hasher: S) -> Self {
        Self {
            entries: Vec::new(),
            slots: Vec::new(),
            hasher,
        }
    }

    pub fn with_capacity_and_hasher(capacity: usize, hasher: S) -> Self {
        Self::with_capacity_and_index(capacity, capacity, hasher)
    }

    /// Reserve dense records and index capacity independently. The second
    /// capacity is expressed in entries, not raw buckets.
    pub fn with_capacity_and_index(capacity: usize, index_capacity: usize, hasher: S) -> Self {
        let buckets = bucket_count(capacity.max(index_capacity));
        let slots = alloc::vec![0; buckets];
        Self {
            entries: Vec::with_capacity(capacity),
            slots,
            hasher,
        }
    }

    #[inline]
    pub fn len(&self) -> usize {
        self.entries.len()
    }
    #[inline]
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }
    pub fn capacity(&self) -> usize {
        self.entries.capacity().min(load_limit(self.slots.len()))
    }
    pub fn hasher(&self) -> &S {
        &self.hasher
    }

    pub fn reserve(&mut self, additional: usize) {
        let needed = self
            .len()
            .checked_add(additional)
            .expect("hash map capacity overflow");
        if needed > load_limit(self.slots.len()) {
            self.rebuild(bucket_count(needed));
        }
        self.entries.reserve(additional);
    }

    /// Reserve the probe index for independently chosen lookup headroom,
    /// without reserving or moving dense key/value storage.
    pub fn reserve_index(&mut self, capacity: usize) {
        if capacity > load_limit(self.slots.len()) {
            self.rebuild(bucket_count(capacity));
        }
    }

    #[cold]
    fn rebuild(&mut self, buckets: usize) {
        let mut slots = alloc::vec![0; buckets];
        let mask = buckets - 1;
        for (i, entry) in self.entries.iter().enumerate() {
            let mut slot = entry.hash as usize & mask;
            while slots[slot] != 0 {
                slot = (slot + 1) & mask;
            }
            slots[slot] = slot_word(entry.hash, i);
        }
        self.slots = slots;
    }

    #[inline]
    fn prepare_vacant(&mut self, hash: u32, slot: usize) -> usize {
        if self.len() < load_limit(self.slots.len()) {
            return slot;
        }
        self.grow_for_insert(hash)
    }

    #[cold]
    fn grow_for_insert(&mut self, hash: u32) -> usize {
        self.rebuild(bucket_count(self.len() + 1));
        let mask = self.slots.len() - 1;
        let mut slot = hash as usize & mask;
        while self.slots[slot] != 0 {
            slot = (slot + 1) & mask;
        }
        slot
    }

    #[inline]
    fn record_slot(&self, index: usize, hash: u32) -> usize {
        let mask = self.slots.len() - 1;
        let mut slot = hash as usize & mask;
        loop {
            // This function is only called for a known live dense index.
            let word = self.slots[slot];
            if word as u32 == index as u32 + 1 {
                return slot;
            }
            slot = (slot + 1) & mask;
        }
    }

    #[inline]
    fn remove_at(&mut self, slot: usize) -> (K, V) {
        let index = slot_index(self.slots[slot]);
        let removed = self.entries.swap_remove(index);
        if index < self.entries.len() {
            let moved_hash = self.entries[index].hash;
            let moved_slot = self.record_slot(self.entries.len(), moved_hash);
            self.slots[moved_slot] = slot_word(moved_hash, index);
        }
        // Close the hole, keeping every entry reachable from its home slot.
        // This needs no tombstone or rehash and calls no user code.
        let mask = self.slots.len() - 1;
        let mut hole = slot;
        let mut next = (slot + 1) & mask;
        loop {
            let word = self.slots[next];
            if word == 0 {
                break;
            }
            let home = slot_hash(word) as usize & mask;
            if hole.wrapping_sub(home) & mask < next.wrapping_sub(home) & mask {
                self.slots[hole] = word;
                hole = next;
            }
            next = (next + 1) & mask;
        }
        self.slots[hole] = 0;
        (removed.key, removed.value)
    }

    #[inline]
    fn append(&mut self, slot: usize, hash: u32, key: K, value: V) -> usize {
        let index = self.entries.len();
        // Push before publishing the index: allocation failure cannot expose
        // a partially initialized entry to lookups.
        self.entries.push(Record { hash, key, value });
        self.slots[slot] = slot_word(hash, index);
        index
    }

    pub fn clear(&mut self) {
        // Vec::clear sets the length to zero before dropping elements. Clear
        // the index first, so a panicking destructor cannot leave stale slots.
        self.slots.fill(0);
        self.entries.clear();
    }

    pub fn iter(&self) -> Iter<'_, K, V> {
        Iter(self.entries.iter())
    }
    pub fn iter_mut(&mut self) -> IterMut<'_, K, V> {
        IterMut(self.entries.iter_mut())
    }
    pub fn keys(&self) -> impl ExactSizeIterator<Item = &K> + DoubleEndedIterator {
        self.entries.iter().map(|e| &e.key)
    }
    pub fn values(&self) -> impl ExactSizeIterator<Item = &V> + DoubleEndedIterator {
        self.entries.iter().map(|e| &e.value)
    }
    pub fn values_mut(&mut self) -> impl ExactSizeIterator<Item = &mut V> + DoubleEndedIterator {
        self.entries.iter_mut().map(|e| &mut e.value)
    }
    /// Consume the table, sort its dense records directly, and yield them
    /// without building a temporary sparse iterator or rehashing. Useful for
    /// callers that need a deterministic order after an aggregation.
    pub fn into_sorted_by_key<T: Ord>(
        mut self,
        mut key: impl FnMut(&K, &V) -> T,
    ) -> IntoIter<K, V> {
        // The index is no longer needed. Drop it before sorting, and do not
        // expose the map again once the dense record order changes.
        drop(self.slots);
        self.entries.sort_unstable_by_key(|e| key(&e.key, &e.value));
        IntoIter(self.entries.into_iter())
    }

    pub fn extract_if<F: FnMut(&K, &mut V) -> bool>(
        &mut self,
        predicate: F,
    ) -> ExtractIf<'_, K, V, S, F> {
        ExtractIf {
            map: self,
            predicate,
            index: 0,
        }
    }
    pub fn retain(&mut self, mut predicate: impl FnMut(&K, &mut V) -> bool) {
        self.extract_if(|key, value| !predicate(key, value))
            .for_each(drop);
    }
}

impl<K, V, S: Default> HashMap<K, V, S> {
    pub fn new() -> Self {
        Self::with_hasher(S::default())
    }
    pub fn with_capacity(capacity: usize) -> Self {
        Self::with_capacity_and_hasher(capacity, S::default())
    }
}
impl<K, V, S: Default> Default for HashMap<K, V, S> {
    fn default() -> Self {
        Self::new()
    }
}

enum Search {
    Found { slot: usize, index: usize },
    Vacant(usize),
}
impl<K, V, S: BuildHasher> HashMap<K, V, S> {
    #[inline(always)]
    fn hash<Q: Hash + ?Sized>(&self, key: &Q) -> u32 {
        self.hasher.hash_one(key) as u32
    }

    #[inline(always)]
    fn search<Q: Equivalent<K> + ?Sized>(&self, hash: u32, key: &Q) -> Search {
        if self.slots.is_empty() {
            return Search::Vacant(0);
        }
        let mask = self.slots.len() - 1;
        let mut slot = hash as usize & mask;
        loop {
            // SAFETY: slots have a nonzero power-of-two length and slot is masked.
            let word = unsafe { *self.slots.get_unchecked(slot) };
            if word == 0 {
                return Search::Vacant(slot);
            }
            if slot_hash(word) == hash {
                // SAFETY: nonzero slots always reference a fully initialized
                // record; insertion, removal and rebuild maintain that invariant.
                let index = slot_index(word);
                let entry = unsafe { self.entries.get_unchecked(index) };
                if key.equivalent(&entry.key) {
                    return Search::Found { slot, index };
                }
            }
            slot = (slot + 1) & mask;
        }
    }

    #[inline(always)]
    fn find<Q: Hash + Equivalent<K> + ?Sized>(&self, key: &Q) -> Option<usize> {
        if self.entries.is_empty() {
            return None;
        }
        match self.search(self.hash(key), key) {
            Search::Found { index, .. } => Some(index),
            Search::Vacant(_) => None,
        }
    }
    #[inline(always)]
    pub fn get<Q: Hash + Equivalent<K> + ?Sized>(&self, key: &Q) -> Option<&V> {
        let i = self.find(key)?;
        // SAFETY: find returned a live record index.
        Some(unsafe { &self.entries.get_unchecked(i).value })
    }
    #[inline(always)]
    pub fn get_key_value<Q: Hash + Equivalent<K> + ?Sized>(&self, key: &Q) -> Option<(&K, &V)> {
        // SAFETY: find returned a live record index.
        let e = unsafe { self.entries.get_unchecked(self.find(key)?) };
        Some((&e.key, &e.value))
    }
    #[inline(always)]
    pub fn get_mut<Q: Hash + Equivalent<K> + ?Sized>(&mut self, key: &Q) -> Option<&mut V> {
        let i = self.find(key)?;
        // SAFETY: find returned a live record index, and we own the map.
        Some(unsafe { &mut self.entries.get_unchecked_mut(i).value })
    }
    #[inline]
    pub fn contains_key<Q: Hash + Equivalent<K> + ?Sized>(&self, key: &Q) -> bool {
        self.find(key).is_some()
    }
    pub fn remove<Q: Hash + Equivalent<K> + ?Sized>(&mut self, key: &Q) -> Option<V> {
        self.remove_entry(key).map(|(_, v)| v)
    }
    pub fn remove_entry<Q: Hash + Equivalent<K> + ?Sized>(&mut self, key: &Q) -> Option<(K, V)> {
        if self.entries.is_empty() {
            return None;
        }
        match self.search(self.hash(key), key) {
            Search::Found { slot, .. } => Some(self.remove_at(slot)),
            Search::Vacant(_) => None,
        }
    }
    #[inline]
    pub fn insert(&mut self, key: K, value: V) -> Option<V>
    where
        K: Hash + Eq,
    {
        let hash = self.hash(&key);
        match self.search(hash, &key) {
            Search::Found { index, .. } => {
                Some(mem::replace(&mut self.entries[index].value, value))
            }
            Search::Vacant(slot) => {
                let slot = self.prepare_vacant(hash, slot);
                self.append(slot, hash, key, value);
                None
            }
        }
    }
    #[inline]
    pub fn entry(&mut self, key: K) -> Entry<'_, K, V, S>
    where
        K: Hash + Eq,
    {
        let hash = self.hash(&key);
        match self.search(hash, &key) {
            Search::Found { index, .. } => Entry::Occupied(OccupiedEntry { map: self, index }),
            Search::Vacant(slot) => Entry::Vacant(VacantEntry {
                map: self,
                key,
                hash,
                slot,
            }),
        }
    }
    #[inline]
    pub fn entry_ref<'a, 'q, Q: Hash + Equivalent<K> + ?Sized>(
        &'a mut self,
        key: &'q Q,
    ) -> EntryRef<'a, 'q, K, V, S, Q> {
        let hash = self.hash(key);
        match self.search(hash, key) {
            Search::Found { index, .. } => EntryRef::Occupied(OccupiedEntry { map: self, index }),
            Search::Vacant(slot) => EntryRef::Vacant(VacantEntryRef {
                map: self,
                key,
                hash,
                slot,
            }),
        }
    }
}

impl<K: Hash + Eq, V, S: BuildHasher> Extend<(K, V)> for HashMap<K, V, S> {
    fn extend<I: IntoIterator<Item = (K, V)>>(&mut self, iter: I) {
        let iter = iter.into_iter();
        self.reserve(iter.size_hint().0);
        for (k, v) in iter {
            self.insert(k, v);
        }
    }
}
impl<K: Hash + Eq, V, S: BuildHasher + Default> FromIterator<(K, V)> for HashMap<K, V, S> {
    fn from_iter<I: IntoIterator<Item = (K, V)>>(iter: I) -> Self {
        let iter = iter.into_iter();
        let mut map = Self::with_capacity(iter.size_hint().0);
        for (k, v) in iter {
            map.insert(k, v);
        }
        map
    }
}
impl<K: Hash + Eq, V: PartialEq, S: BuildHasher> PartialEq for HashMap<K, V, S> {
    fn eq(&self, other: &Self) -> bool {
        self.len() == other.len() && self.iter().all(|(k, v)| other.get(k) == Some(v))
    }
}
impl<K: Hash + Eq, V: Eq, S: BuildHasher> Eq for HashMap<K, V, S> {}
impl<K: fmt::Debug, V: fmt::Debug, S> fmt::Debug for HashMap<K, V, S> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_map().entries(self).finish()
    }
}
impl<K, V, S: BuildHasher, Q: Hash + Equivalent<K> + ?Sized> Index<&Q> for HashMap<K, V, S> {
    type Output = V;
    fn index(&self, key: &Q) -> &V {
        self.get(key).expect("no entry found for key")
    }
}

pub struct Iter<'a, K, V>(slice::Iter<'a, Record<K, V>>);
impl<'a, K, V> Iterator for Iter<'a, K, V> {
    type Item = (&'a K, &'a V);
    #[inline]
    fn next(&mut self) -> Option<Self::Item> {
        self.0.next().map(|e| (&e.key, &e.value))
    }
    fn size_hint(&self) -> (usize, Option<usize>) {
        self.0.size_hint()
    }
}
impl<K, V> ExactSizeIterator for Iter<'_, K, V> {}
impl<K, V> FusedIterator for Iter<'_, K, V> {}
pub struct IterMut<'a, K, V>(slice::IterMut<'a, Record<K, V>>);
impl<'a, K, V> Iterator for IterMut<'a, K, V> {
    type Item = (&'a K, &'a mut V);
    #[inline]
    fn next(&mut self) -> Option<Self::Item> {
        self.0.next().map(|e| (&e.key, &mut e.value))
    }
    fn size_hint(&self) -> (usize, Option<usize>) {
        self.0.size_hint()
    }
}
impl<K, V> ExactSizeIterator for IterMut<'_, K, V> {}
impl<K, V> FusedIterator for IterMut<'_, K, V> {}
pub struct IntoIter<K, V>(alloc::vec::IntoIter<Record<K, V>>);
impl<K, V> Iterator for IntoIter<K, V> {
    type Item = (K, V);
    #[inline]
    fn next(&mut self) -> Option<Self::Item> {
        self.0.next().map(|e| (e.key, e.value))
    }
    fn size_hint(&self) -> (usize, Option<usize>) {
        self.0.size_hint()
    }
}
impl<K, V> ExactSizeIterator for IntoIter<K, V> {}
impl<K, V> FusedIterator for IntoIter<K, V> {}
impl<'a, K, V, S> IntoIterator for &'a HashMap<K, V, S> {
    type Item = (&'a K, &'a V);
    type IntoIter = Iter<'a, K, V>;
    fn into_iter(self) -> Self::IntoIter {
        self.iter()
    }
}
impl<'a, K, V, S> IntoIterator for &'a mut HashMap<K, V, S> {
    type Item = (&'a K, &'a mut V);
    type IntoIter = IterMut<'a, K, V>;
    fn into_iter(self) -> Self::IntoIter {
        self.iter_mut()
    }
}
impl<K, V, S> IntoIterator for HashMap<K, V, S> {
    type Item = (K, V);
    type IntoIter = IntoIter<K, V>;
    fn into_iter(self) -> Self::IntoIter {
        IntoIter(self.entries.into_iter())
    }
}

pub struct ExtractIf<'a, K, V, S, F> {
    map: &'a mut HashMap<K, V, S>,
    predicate: F,
    index: usize,
}
impl<K, V, S, F: FnMut(&K, &mut V) -> bool> Iterator for ExtractIf<'_, K, V, S, F> {
    type Item = (K, V);
    fn next(&mut self) -> Option<Self::Item> {
        while self.index < self.map.len() {
            let e = &mut self.map.entries[self.index];
            if (self.predicate)(&e.key, &mut e.value) {
                let hash = e.hash;
                let slot = self.map.record_slot(self.index, hash);
                return Some(self.map.remove_at(slot));
            }
            self.index += 1;
        }
        None
    }
    fn size_hint(&self) -> (usize, Option<usize>) {
        (0, Some(self.map.len() - self.index))
    }
}
impl<K, V, S, F: FnMut(&K, &mut V) -> bool> FusedIterator for ExtractIf<'_, K, V, S, F> {}

pub enum Entry<'a, K, V, S> {
    Occupied(OccupiedEntry<'a, K, V, S>),
    Vacant(VacantEntry<'a, K, V, S>),
}
impl<'a, K, V, S> Entry<'a, K, V, S> {
    #[inline]
    pub fn and_modify(mut self, f: impl FnOnce(&mut V)) -> Self {
        if let Self::Occupied(ref mut e) = self {
            f(e.get_mut());
        }
        self
    }
    #[inline]
    pub fn or_insert(self, value: V) -> &'a mut V {
        match self {
            Self::Occupied(e) => e.into_mut(),
            Self::Vacant(e) => e.insert(value),
        }
    }
    #[inline]
    pub fn or_insert_with(self, f: impl FnOnce() -> V) -> &'a mut V {
        match self {
            Self::Occupied(e) => e.into_mut(),
            Self::Vacant(e) => e.insert(f()),
        }
    }
    pub fn or_default(self) -> &'a mut V
    where
        V: Default,
    {
        self.or_insert_with(V::default)
    }
}
pub struct OccupiedEntry<'a, K, V, S> {
    map: &'a mut HashMap<K, V, S>,
    index: usize,
}
impl<'a, K, V, S> OccupiedEntry<'a, K, V, S> {
    pub fn key(&self) -> &K {
        &self.map.entries[self.index].key
    }
    pub fn get(&self) -> &V {
        &self.map.entries[self.index].value
    }
    pub fn get_mut(&mut self) -> &mut V {
        &mut self.map.entries[self.index].value
    }
    pub fn into_mut(self) -> &'a mut V {
        &mut self.map.entries[self.index].value
    }
    pub(crate) fn into_key(self) -> &'a K {
        &self.map.entries[self.index].key
    }
    pub fn insert(&mut self, value: V) -> V {
        mem::replace(self.get_mut(), value)
    }
    pub fn remove_entry(self) -> (K, V) {
        let slot = self
            .map
            .record_slot(self.index, self.map.entries[self.index].hash);
        self.map.remove_at(slot)
    }
    pub fn remove(self) -> V {
        self.remove_entry().1
    }
}
pub struct VacantEntry<'a, K, V, S> {
    map: &'a mut HashMap<K, V, S>,
    key: K,
    hash: u32,
    slot: usize,
}
impl<'a, K, V, S> VacantEntry<'a, K, V, S> {
    pub fn key(&self) -> &K {
        &self.key
    }
    #[inline]
    pub fn insert(self, value: V) -> &'a mut V {
        let slot = self.map.prepare_vacant(self.hash, self.slot);
        let index = self.map.append(slot, self.hash, self.key, value);
        &mut self.map.entries[index].value
    }
}
pub enum EntryRef<'a, 'q, K, V, S, Q: ?Sized> {
    Occupied(OccupiedEntry<'a, K, V, S>),
    Vacant(VacantEntryRef<'a, 'q, K, V, S, Q>),
}
pub struct VacantEntryRef<'a, 'q, K, V, S, Q: ?Sized> {
    map: &'a mut HashMap<K, V, S>,
    key: &'q Q,
    hash: u32,
    slot: usize,
}
impl<'a, 'q, K, V, S, Q: ?Sized> VacantEntryRef<'a, 'q, K, V, S, Q> {
    pub fn key(&self) -> &Q {
        self.key
    }
    #[inline]
    pub fn insert(self, value: V) -> &'a mut V
    where
        K: From<&'q Q>,
    {
        let key = K::from(self.key);
        self.insert_with_key(key, value)
    }
    #[inline]
    pub(crate) fn insert_key_with_value(self, key: K, value: V) -> &'a K {
        let slot = self.map.prepare_vacant(self.hash, self.slot);
        let index = self.map.append(slot, self.hash, key, value);
        &self.map.entries[index].key
    }
    /// The new owned key must be equivalent to and hash identically to the
    /// borrowed key. As with Hash/Eq, violating that is a map logic error.
    pub fn insert_with_key(self, key: K, value: V) -> &'a mut V {
        let slot = self.map.prepare_vacant(self.hash, self.slot);
        let index = self.map.append(slot, self.hash, key, value);
        &mut self.map.entries[index].value
    }
}
