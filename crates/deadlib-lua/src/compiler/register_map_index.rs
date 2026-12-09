//! Temporary lookup for register masks already owned by the compiler.
use crate::{Error, memory::AstBuffer};

/// Hash the fixed-width register mask without a serial generic Hash state.
/// Multiplication mixes all four words independently before the avalanche.
#[inline]
fn mask_hash(key: &[u64; 4]) -> usize {
    let hash = key[0].wrapping_mul(0x9e37_79b1_85eb_ca87)
        ^ key[1].wrapping_mul(0xc2b2_ae3d_27d4_eb4f).rotate_left(13)
        ^ key[2].wrapping_mul(0x1656_67b1_9e37_79f9).rotate_left(31)
        ^ key[3].wrapping_mul(0x85eb_ca77_c2b2_ae63).rotate_left(47);
    finish_hash(hash)
}
#[inline]
fn finish_hash(hash: u64) -> usize {
    let hash = (hash ^ (hash >> 29)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    (hash ^ (hash >> 32)) as usize
}
#[inline]
fn narrow_hash(key: u64) -> usize {
    finish_hash(key.wrapping_mul(0x9e37_79b1_85eb_ca87))
}
#[derive(Default)]
pub(super) struct Index {
    slots: AstBuffer<u32>,
}

impl Index {
    pub(super) const LINEAR_LIMIT: usize = 16;
    // A one-based u16 index needs one additional bit. Use the other bits
    // to reject collisions without fetching the four-word register mask.
    const INDEX_MASK: u32 = (u16::MAX as u32 + 1) * 2 - 1;

    /// Attach only during synchronous closed compilation. The caller must
    /// detach before returning reusable compiler storage to Spare.
    #[allow(unsafe_code)]
    pub(super) unsafe fn attach_empty(&mut self, storage: &mut [std::mem::MaybeUninit<u32>]) {
        if self.slots.capacity() == 0 {
            // SAFETY: the compiler retains the exclusive caller workspace
            // until detach, including if the root is parked in a parent list.
            unsafe {
                self.slots.attach(
                    std::ptr::NonNull::new(storage.as_mut_ptr().cast()).unwrap(),
                    storage.len(),
                );
            }
        }
    }
    pub(super) fn detach(&mut self) {
        self.slots.detach();
    }
    #[cfg(test)]
    pub(super) fn is_owned(&self) -> bool {
        self.slots.capacity() == self.slots.allocated_capacity()
    }
    pub(super) fn clear(&mut self) {
        self.slots.clear();
    }

    pub(super) fn get(&self, maps: &[[u64; 4]], key: &[u64; 4]) -> Option<u16> {
        self.get_hashed::<false>(maps, key, mask_hash(key))
    }
    #[cfg(test)]
    pub(super) fn get_narrow(&self, maps: &[[u64; 4]], key: &[u64; 4]) -> Option<u16> {
        debug_assert_eq!(key[1..], [0; 3]);
        self.get_hashed::<true>(maps, key, narrow_hash(key[0]))
    }
    #[inline]
    pub(super) fn get_narrow_u64(&self, maps: &[u64], key: u64) -> Option<u16> {
        let hash = narrow_hash(key);
        let tag = hash as u32 & !Self::INDEX_MASK;
        let mask = self.slots.len() - 1;
        let mut slot = hash & mask;
        loop {
            let word = self.slots[slot];
            if word == 0 {
                return None;
            }
            if word & !Self::INDEX_MASK == tag {
                let index = (word & Self::INDEX_MASK) - 1;
                if maps[index as usize] == key {
                    return Some(index as u16);
                }
            }
            slot = (slot + 1) & mask;
        }
    }
    #[inline]
    fn get_hashed<const NARROW: bool>(
        &self,
        maps: &[[u64; 4]],
        key: &[u64; 4],
        hash: usize,
    ) -> Option<u16> {
        let tag = hash as u32 & !Self::INDEX_MASK;
        let mask = self.slots.len() - 1;
        let mut slot = hash & mask;
        loop {
            let word = self.slots[slot];
            if word == 0 {
                return None;
            }
            if word & !Self::INDEX_MASK == tag {
                let index = (word & Self::INDEX_MASK) - 1;
                let map = &maps[index as usize];
                if if NARROW {
                    map[0] == key[0]
                } else {
                    *map == *key
                } {
                    return Some(index as u16);
                }
            }
            slot = (slot + 1) & mask;
        }
    }

    pub(super) fn reserve(&mut self, maps: &[[u64; 4]], count: usize) -> Result<(), Error> {
        if count <= Self::LINEAR_LIMIT || count <= self.slots.len() / 2 {
            return Ok(());
        }
        self.slots
            .try_resize_copy((2 * count).next_power_of_two(), 0)?;
        self.slots.fill(0);
        for (index, key) in maps.iter().enumerate() {
            self.insert(key, index as u16);
        }
        Ok(())
    }
    pub(super) fn reserve_narrow(&mut self, maps: &[u64], count: usize) -> Result<(), Error> {
        if count <= Self::LINEAR_LIMIT || count <= self.slots.len() / 2 {
            return Ok(());
        }
        self.slots
            .try_resize_copy((2 * count).next_power_of_two(), 0)?;
        self.slots.fill(0);
        for (index, &key) in maps.iter().enumerate() {
            self.insert_narrow(key, index as u16);
        }
        Ok(())
    }

    pub(super) fn insert(&mut self, key: &[u64; 4], index: u16) {
        self.insert_hashed(mask_hash(key), index);
    }
    pub(super) fn insert_narrow(&mut self, key: u64, index: u16) {
        self.insert_hashed(narrow_hash(key), index);
    }
    #[inline]
    fn insert_hashed(&mut self, hash: usize, index: u16) {
        let mask = self.slots.len() - 1;
        let mut slot = hash & mask;
        while self.slots[slot] != 0 {
            slot = (slot + 1) & mask;
        }
        self.slots[slot] = (u32::from(index) + 1) | (hash as u32 & !Self::INDEX_MASK);
    }
}

#[cfg(test)]
#[test]
fn growth_preserves_every_map_id_including_the_last_u16() {
    let mut index = Index::default();
    let mut maps = Vec::new();
    for id in 0..=u16::MAX {
        let value = u64::from(id);
        let key = [value & 0x7f, value << 24, 0, value];
        let count = maps.len() + 1;
        index.reserve(&maps, count).unwrap();
        maps.push(key);
        if count > Index::LINEAR_LIMIT {
            index.insert(&key, id);
        }
    }
    for (id, key) in maps.iter().enumerate() {
        assert_eq!(index.get(&maps, key), Some(id as u16));
    }
    assert_eq!(index.get(&maps, &[0, 0, 1, 0]), None);
}

#[cfg(test)]
#[test]
fn narrow_index_uses_the_same_buckets_when_a_function_grows_wide() {
    let mut index = Index::default();
    let mut maps = Vec::new();
    for n in 0..512u64 {
        let key = [n.wrapping_mul(0x123456789abcdef), 0, 0, 0];
        assert_eq!(mask_hash(&key), narrow_hash(key[0]));
        let count = maps.len() + 1;
        index.reserve(&maps, count).unwrap();
        maps.push(key);
        if count > Index::LINEAR_LIMIT {
            index.insert_narrow(key[0], n as u16);
        }
    }
    for (i, key) in maps.iter().enumerate() {
        assert_eq!(index.get_narrow(&maps, key), Some(i as u16));
        assert_eq!(index.get(&maps, key), Some(i as u16));
    }
    let wide = [0, 1, 0, 0];
    index.reserve(&maps, maps.len() + 1).unwrap();
    maps.push(wide);
    index.insert(&wide, 512);
    assert_eq!(index.get(&maps, &wide), Some(512));
    assert_eq!(index.get(&maps, &[0; 4]), Some(0));
}
