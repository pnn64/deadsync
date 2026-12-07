//! Hash sets use the same dense borrowed-key table.
use crate::hash_map::{EntryRef, Equivalent, HashMap};
use core::hash::{BuildHasher, Hash};

#[derive(Clone)]
pub struct HashSet<K, S>(HashMap<K, (), S>);
impl<K, S: Default> HashSet<K, S> {
    pub fn new() -> Self {
        Self(HashMap::new())
    }
    pub fn with_capacity(capacity: usize) -> Self {
        Self::with_capacity_and_hasher(capacity, S::default())
    }
}
impl<K, S: Default> Default for HashSet<K, S> {
    fn default() -> Self {
        Self::new()
    }
}
impl<K, S> HashSet<K, S> {
    pub const fn with_hasher(hasher: S) -> Self {
        Self(HashMap::with_hasher(hasher))
    }
    pub fn with_capacity_and_hasher(capacity: usize, hasher: S) -> Self {
        // Sets are often used as repeated-probe deduplication filters.
        // Reserve extra index space without overallocating key storage.
        Self(HashMap::with_capacity_and_index(
            capacity,
            capacity.saturating_mul(2),
            hasher,
        ))
    }
    pub fn len(&self) -> usize {
        self.0.len()
    }
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
    pub fn clear(&mut self) {
        self.0.clear()
    }
    pub fn iter(&self) -> impl ExactSizeIterator<Item = &K> + DoubleEndedIterator {
        self.0.keys()
    }
}
impl<K, S: BuildHasher> HashSet<K, S> {
    #[inline]
    pub fn insert(&mut self, key: K) -> bool
    where
        K: Hash + Eq,
    {
        self.0.insert(key, ()).is_none()
    }
    pub fn contains<Q: Hash + Equivalent<K> + ?Sized>(&self, key: &Q) -> bool {
        self.0.contains_key(key)
    }
    pub fn get<Q: Hash + Equivalent<K> + ?Sized>(&self, key: &Q) -> Option<&K> {
        self.0.get_key_value(key).map(|(k, _)| k)
    }
    pub fn remove<Q: Hash + Equivalent<K> + ?Sized>(&mut self, key: &Q) -> bool {
        self.0.remove(key).is_some()
    }
    /// Insert a borrowed key, constructing its owned form only on a miss.
    #[inline]
    pub fn insert_ref<Q: Hash + Equivalent<K> + ?Sized>(
        &mut self,
        key: &Q,
        make: impl FnOnce(&Q) -> K,
    ) -> bool {
        match self.0.entry_ref(key) {
            EntryRef::Occupied(_) => false,
            EntryRef::Vacant(e) => {
                e.insert_with_key(make(key), ());
                true
            }
        }
    }

    /// Inserts only on a miss. The produced key must hash and compare
    /// equivalently to the borrowed probe.
    #[inline]
    pub fn get_or_insert_with<Q: Hash + Equivalent<K> + ?Sized>(
        &mut self,
        key: &Q,
        make: impl FnOnce(&Q) -> K,
    ) -> &K {
        match self.0.entry_ref(key) {
            EntryRef::Occupied(e) => e.into_key(),
            EntryRef::Vacant(e) => e.insert_key_with_value(make(key), ()),
        }
    }
}
