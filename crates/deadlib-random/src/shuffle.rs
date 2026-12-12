use super::{LOCAL, Stream};

impl Stream {
    // Canon's single-sample correction. The strict comparison and the
    // conditional second draw both matter for the rest of the stream.
    #[inline]
    fn below(&mut self, limit: u32) -> u32 {
        let product = u64::from(self.word()) * u64::from(limit);
        let mut index = (product >> 32) as u32;
        let low = product as u32;
        if low > limit.wrapping_neg() {
            let extra = (u64::from(self.word()) * u64::from(limit)) >> 32;
            index += low.overflowing_add(extra as u32).1 as u32;
        }
        index
    }

    #[cfg(target_pointer_width = "64")]
    fn wide(&mut self, limit: u64) -> usize {
        let product = u128::from(self.double()) * u128::from(limit);
        let mut index = (product >> 64) as usize;
        let low = product as u64;
        if low > limit.wrapping_neg() {
            let extra = (u128::from(self.double()) * u128::from(limit)) >> 64;
            index += low.overflowing_add(extra as u64).1 as usize;
        }
        index
    }
}

// One draw encodes consecutive swap positions in mixed radix. Always use
// the full product that fits in u32, even when the slice ends mid-group.
const fn group(first: u32) -> (u32, u32) {
    let mut last = first;
    let mut product = first;
    while let Some(next) = product.checked_mul(last + 1) {
        product = next;
        last += 1;
    }
    (product, last)
}

// Cache all groups of three or more swaps (through radix 1626).
static GROUPS: [(u32, u32); 514] = {
    let mut groups = [(0, 0); 514];
    let mut i = 0;
    let mut first = 2;
    while i < groups.len() {
        groups[i] = group(first);
        first = groups[i].1 + 1;
        i += 1;
    }
    assert!(first == 1627);
    groups
};

/// Shuffle in place, using the ascending Fisher-Yates order of the pack search.
pub fn shuffle<T>(values: &mut [T]) {
    if values.len() < 2 {
        return;
    }
    LOCAL.with_borrow_mut(|rng| {
        if values.len() >= u32::MAX as usize {
            // At this length the reference stops batching even the early draws.
            for i in 0..values.len() {
                #[cfg(target_pointer_width = "64")]
                if i >= u32::MAX as usize {
                    values.swap(i, rng.wide(i as u64 + 1));
                    continue;
                }
                values.swap(i, rng.below(i as u32 + 1) as usize);
            }
            return;
        }
        let len = values.len() as u32;
        let mut first = 2;
        for &(limit, last) in &GROUPS {
            let mut chunk = rng.below(limit);
            if len < last {
                for radix in first..=len {
                    values.swap((radix - 1) as usize, (chunk % radix) as usize);
                    chunk /= radix;
                }
                return;
            }
            for radix in first..last {
                values.swap((radix - 1) as usize, (chunk % radix) as usize);
                chunk /= radix;
            }
            values.swap((last - 1) as usize, chunk as usize);
            if last == len {
                return;
            }
            first = last + 1;
        }
        // Exactly two consecutive factors fit until the first reaches 65536.
        while first <= len && first < 65536 {
            let chunk = rng.below(first * (first + 1));
            values.swap((first - 1) as usize, (chunk % first) as usize);
            if first == len {
                return;
            }
            values.swap(first as usize, (chunk / first) as usize);
            first += 2;
        }
        for radix in first..=len {
            values.swap((radix - 1) as usize, rng.below(radix) as usize);
        }
    })
}
