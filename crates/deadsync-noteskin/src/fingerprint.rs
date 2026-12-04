//! Seed-zero XXH64 for persistent noteskin cache and asset keys.

const PRIME1: u64 = 11_400_714_785_074_694_791;
const PRIME2: u64 = 14_029_467_366_897_019_727;
const PRIME3: u64 = 1_609_587_929_392_839_161;
const PRIME4: u64 = 9_650_029_242_287_828_579;
const PRIME5: u64 = 2_870_177_450_012_600_261;

pub(crate) struct Fingerprint {
    lanes: [u64; 4],
    bytes: u64,
    tail: [u8; 32],
}

impl Fingerprint {
    pub(crate) fn new() -> Self {
        Self {
            lanes: [
                PRIME1.wrapping_add(PRIME2),
                PRIME2,
                0,
                0u64.wrapping_sub(PRIME1),
            ],
            bytes: 0,
            tail: [0; 32],
        }
    }

    pub(crate) fn write(&mut self, mut input: &[u8]) {
        let buffered = self.bytes as usize & 31;
        self.bytes = self.bytes.wrapping_add(input.len() as u64);
        if buffered != 0 {
            let Some((head, rest)) = input.split_at_checked(32 - buffered) else {
                self.tail[buffered..buffered + input.len()].copy_from_slice(input);
                return;
            };
            self.tail[buffered..].copy_from_slice(head);
            mix_block(&mut self.lanes, &self.tail);
            input = rest;
        }
        let (blocks, tail) = input.as_chunks::<32>();
        for block in blocks {
            mix_block(&mut self.lanes, block);
        }
        self.tail[..tail.len()].copy_from_slice(tail);
    }

    #[inline]
    pub(crate) fn write_u32(&mut self, value: u32) {
        // Preserve the existing Hasher::write_u32 byte order for stored keys.
        self.write(&value.to_ne_bytes());
    }

    pub(crate) fn finish(&self) -> u64 {
        let mut hash = PRIME5;
        if self.bytes >= 32 {
            let [a, b, c, d] = self.lanes;
            hash = a
                .rotate_left(1)
                .wrapping_add(b.rotate_left(7))
                .wrapping_add(c.rotate_left(12))
                .wrapping_add(d.rotate_left(18));
            for lane in self.lanes {
                hash ^= mix_lane(0, lane);
                hash = hash.wrapping_mul(PRIME1).wrapping_add(PRIME4);
            }
        }
        hash = hash.wrapping_add(self.bytes);
        let tail = &self.tail[..self.bytes as usize & 31];
        let (words, tail) = tail.as_chunks::<8>();
        for &word in words {
            hash ^= mix_lane(0, u64::from_le_bytes(word));
            hash = hash
                .rotate_left(27)
                .wrapping_mul(PRIME1)
                .wrapping_add(PRIME4);
        }
        let (word, tail) = tail.as_chunks::<4>();
        if let Some(&word) = word.first() {
            hash ^= u64::from(u32::from_le_bytes(word)).wrapping_mul(PRIME1);
            hash = hash
                .rotate_left(23)
                .wrapping_mul(PRIME2)
                .wrapping_add(PRIME3);
        }
        for &byte in tail {
            hash ^= u64::from(byte).wrapping_mul(PRIME5);
            hash = hash.rotate_left(11).wrapping_mul(PRIME1);
        }
        hash ^= hash >> 33;
        hash = hash.wrapping_mul(PRIME2);
        hash ^= hash >> 29;
        hash = hash.wrapping_mul(PRIME3);
        hash ^ (hash >> 32)
    }
}

#[inline]
fn mix_block(lanes: &mut [u64; 4], block: &[u8; 32]) {
    for (lane, &word) in lanes.iter_mut().zip(block.as_chunks::<8>().0) {
        *lane = mix_lane(*lane, u64::from_le_bytes(word));
    }
}

#[inline]
fn mix_lane(lane: u64, word: u64) -> u64 {
    lane.wrapping_add(word.wrapping_mul(PRIME2))
        .rotate_left(31)
        .wrapping_mul(PRIME1)
}

#[cfg(test)]
mod tests {
    use super::Fingerprint;

    #[test]
    fn xxh64_matches_previous_fingerprints_and_is_independent_of_write_boundaries() {
        let bytes = std::array::from_fn::<_, 256, _>(|i| (i * 113 + 37) as u8);
        let mut total = Fingerprint::new();
        for len in 0..=bytes.len() {
            let input = &bytes[..len];
            let mut single = Fingerprint::new();
            single.write(input);
            let expected = single.finish();
            for boundary in 0..=len {
                let mut split = Fingerprint::new();
                split.write(&input[..boundary]);
                split.write(&[]);
                split.write(&input[boundary..]);
                assert_eq!(split.finish(), expected, "len {len}, split {boundary}");
            }
            total.write(&expected.to_le_bytes());
        }
        // Generated with the previous twox_hash::XxHash64::oneshot (seed 0).
        assert_eq!(total.finish(), 0x957e_9b34_dad5_263a);
    }
}
