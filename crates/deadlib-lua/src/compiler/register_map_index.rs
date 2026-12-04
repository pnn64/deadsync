//! Temporary lookup for register masks already owned by the compiler.
use crate::{
    Error,
    memory::fallible::{VecExt, index_hash},
};

#[derive(Default)]
pub(super) struct Index {
    slots: Vec<u32>,
}

impl Index {
    pub(super) const LINEAR_LIMIT: usize = 16;
    // A one-based u16 index needs one additional bit. Use the other bits
    // to reject collisions without fetching the four-word register mask.
    const INDEX_MASK: u32 = (u16::MAX as u32 + 1) * 2 - 1;

    pub(super) fn clear(&mut self) {
        self.slots.clear();
    }

    pub(super) fn get(&self, maps: &[[u64; 4]], key: &[u64; 4]) -> Option<u16> {
        let hash = index_hash(key);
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
                if maps[index as usize] == *key {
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
        self.slots.try_resize((2 * count).next_power_of_two(), 0)?;
        self.slots.fill(0);
        for (index, key) in maps.iter().enumerate() {
            self.insert(key, index as u16);
        }
        Ok(())
    }

    pub(super) fn insert(&mut self, key: &[u64; 4], index: u16) {
        let hash = index_hash(key);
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
