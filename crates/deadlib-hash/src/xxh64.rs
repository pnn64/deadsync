use core::hash::Hasher;

const PRIME1: u64 = 11_400_714_785_074_694_791;
const PRIME2: u64 = 14_029_467_366_897_019_727;
const PRIME3: u64 = 1_609_587_929_392_839_161;
const PRIME4: u64 = 9_650_029_242_287_828_579;
const PRIME5: u64 = 2_870_177_450_012_600_261;
const STRIPE: usize = 32;

/// Hash contiguous bytes with XXH64 and the supplied seed.
#[inline]
#[must_use]
pub fn xxh64(seed: u64, bytes: &[u8]) -> u64 {
    let len = bytes.len() as u64;
    if bytes.len() < STRIPE {
        return finish_tail(seed.wrapping_add(PRIME5).wrapping_add(len), bytes);
    }
    hash_stripes(seed, bytes)
}

#[inline]
fn hash_stripes(seed: u64, bytes: &[u8]) -> u64 {
    let (stripes, tail) = bytes.as_chunks::<STRIPE>();
    let hash = merge_lanes(mix_stripes(initial_lanes(seed), stripes));
    finish_tail(hash.wrapping_add(bytes.len() as u64), tail)
}

/// Streaming XXH64. The default seed is zero.
///
/// `Hasher`'s integer methods feed native-endian bytes. The algorithm itself
/// consumes little-endian lanes and produces the same digest across write splits.
#[derive(Clone, Debug)]
pub struct Xxh64 {
    lanes: [u64; 4],
    len: u64,
    tail: [u8; STRIPE],
}

impl Xxh64 {
    #[inline]
    #[must_use]
    pub const fn with_seed(seed: u64) -> Self {
        Self {
            lanes: initial_lanes(seed),
            len: 0,
            tail: [0; STRIPE],
        }
    }

    #[inline]
    fn write_stripes(&mut self, input: &[u8], buffered: usize) {
        let input = if buffered == 0 {
            input
        } else {
            let (head, rest) = input.split_at(STRIPE - buffered);
            self.tail[buffered..].copy_from_slice(head);
            self.lanes = mix_stripe(self.lanes, &self.tail);
            rest
        };
        let (stripes, tail) = input.as_chunks::<STRIPE>();
        self.lanes = mix_stripes(self.lanes, stripes);
        self.tail[..tail.len()].copy_from_slice(tail);
    }

    #[inline]
    fn write_word<const N: usize>(&mut self, bytes: [u8; N]) {
        let buffered = self.len as usize & (STRIPE - 1);
        if buffered + N >= STRIPE {
            self.write(&bytes);
        } else {
            self.tail[buffered..][..N].copy_from_slice(&bytes);
            self.len = self.len.wrapping_add(N as u64);
        }
    }
}

impl Default for Xxh64 {
    #[inline]
    fn default() -> Self {
        Self::with_seed(0)
    }
}

impl Hasher for Xxh64 {
    #[inline]
    fn write(&mut self, input: &[u8]) {
        let buffered = self.len as usize & (STRIPE - 1);
        self.len = self.len.wrapping_add(input.len() as u64);
        if input.len() < STRIPE - buffered {
            self.tail[buffered..buffered + input.len()].copy_from_slice(input);
        } else {
            self.write_stripes(input, buffered);
        }
    }

    #[inline]
    fn write_u8(&mut self, value: u8) {
        self.write_word([value]);
    }

    #[inline]
    fn write_u32(&mut self, value: u32) {
        self.write_word(value.to_ne_bytes());
    }

    #[inline]
    fn write_u64(&mut self, value: u64) {
        self.write_word(value.to_ne_bytes());
    }

    #[inline]
    fn write_usize(&mut self, value: usize) {
        self.write_word(value.to_ne_bytes());
    }

    #[inline]
    fn finish(&self) -> u64 {
        let hash = if self.len < STRIPE as u64 {
            // Before the first stripe, lane three still contains the seed.
            self.lanes[2].wrapping_add(PRIME5)
        } else {
            merge_lanes(self.lanes)
        };
        finish_tail(
            hash.wrapping_add(self.len),
            &self.tail[..self.len as usize & (STRIPE - 1)],
        )
    }
}

#[inline]
const fn initial_lanes(seed: u64) -> [u64; 4] {
    [
        seed.wrapping_add(PRIME1).wrapping_add(PRIME2),
        seed.wrapping_add(PRIME2),
        seed,
        seed.wrapping_sub(PRIME1),
    ]
}

#[inline]
fn mix_stripes(mut lanes: [u64; 4], stripes: &[[u8; STRIPE]]) -> [u64; 4] {
    for stripe in stripes {
        lanes = mix_stripe(lanes, stripe);
    }
    lanes
}

#[inline]
fn mix_stripe(lanes: [u64; 4], stripe: &[u8; STRIPE]) -> [u64; 4] {
    let [a, b, c, d] = lanes;
    let (&[w, x, y, z], _) = stripe.as_chunks::<8>() else {
        unreachable!("four lanes per stripe");
    };
    [
        mix_lane(a, u64::from_le_bytes(w)),
        mix_lane(b, u64::from_le_bytes(x)),
        mix_lane(c, u64::from_le_bytes(y)),
        mix_lane(d, u64::from_le_bytes(z)),
    ]
}

#[inline]
const fn mix_lane(lane: u64, word: u64) -> u64 {
    lane.wrapping_add(word.wrapping_mul(PRIME2))
        .rotate_left(31)
        .wrapping_mul(PRIME1)
}

#[inline]
fn merge_lanes(lanes: [u64; 4]) -> u64 {
    let [a, b, c, d] = lanes;
    let mut hash = a
        .rotate_left(1)
        .wrapping_add(b.rotate_left(7))
        .wrapping_add(c.rotate_left(12))
        .wrapping_add(d.rotate_left(18));
    for lane in lanes {
        hash ^= mix_lane(0, lane);
        hash = hash.wrapping_mul(PRIME1).wrapping_add(PRIME4);
    }
    hash
}

#[inline]
fn finish_tail(mut hash: u64, tail: &[u8]) -> u64 {
    let tail = if let Some((word, rest)) = tail.split_first_chunk::<8>() {
        hash = mix_tail_word(hash, word);
        if let Some((word, rest)) = rest.split_first_chunk::<8>() {
            hash = mix_tail_word(hash, word);
            if let Some((word, rest)) = rest.split_first_chunk::<8>() {
                hash = mix_tail_word(hash, word);
                rest
            } else {
                rest
            }
        } else {
            rest
        }
    } else {
        tail
    };
    let tail = if let Some((&word, tail)) = tail.split_first_chunk::<4>() {
        hash ^= u64::from(u32::from_le_bytes(word)).wrapping_mul(PRIME1);
        hash = hash
            .rotate_left(23)
            .wrapping_mul(PRIME2)
            .wrapping_add(PRIME3);
        tail
    } else {
        tail
    };
    hash = match *tail {
        [] => hash,
        [a] => mix_tail_byte(hash, a),
        [a, b] => mix_tail_byte(mix_tail_byte(hash, a), b),
        [a, b, c] => mix_tail_byte(mix_tail_byte(mix_tail_byte(hash, a), b), c),
        _ => unreachable!("fewer than four tail bytes"),
    };
    hash ^= hash >> 33;
    hash = hash.wrapping_mul(PRIME2);
    hash ^= hash >> 29;
    hash = hash.wrapping_mul(PRIME3);
    hash ^ (hash >> 32)
}

#[inline]
fn mix_tail_word(hash: u64, word: &[u8; 8]) -> u64 {
    (hash ^ mix_lane(0, u64::from_le_bytes(*word)))
        .rotate_left(27)
        .wrapping_mul(PRIME1)
        .wrapping_add(PRIME4)
}

#[inline]
fn mix_tail_byte(hash: u64, byte: u8) -> u64 {
    (hash ^ u64::from(byte).wrapping_mul(PRIME5))
        .rotate_left(11)
        .wrapping_mul(PRIME1)
}
