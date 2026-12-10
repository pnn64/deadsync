//! Internal byte hashing for string and constant indices.

const A: u64 = 0x9e3779b185ebca87;
const B: u64 = 0xc2b2ae3d27d4eb4f;
const INITIAL_LANES: [u64; 4] = [A, B, !A, !B];

const fn mix_lanes([a, b, c, d]: [u64; 4]) -> u64 {
    a.wrapping_add(b.rotate_left(13)) ^ c.rotate_left(31).wrapping_add(d.rotate_left(47))
}

fn word(bytes: &[u8]) -> u64 {
    u64::from_le_bytes(bytes[..8].try_into().unwrap())
}

fn mix_word(hash: u64, word: u64) -> u64 {
    (hash ^ word).rotate_left(27).wrapping_mul(B)
}

fn tail(bytes: &[u8]) -> u64 {
    let n = bytes.len();
    if n >= 4 {
        u64::from(u32::from_le_bytes(bytes[..4].try_into().unwrap()))
            | (u64::from(u32::from_le_bytes(bytes[n - 4..].try_into().unwrap())) << 32)
    } else if n != 0 {
        u64::from(bytes[0]) | (u64::from(bytes[n / 2]) << 8) | (u64::from(bytes[n - 1]) << 16)
    } else {
        0
    }
}

#[inline]
fn blocks_hash(lanes: &mut [u64; 4], blocks: &[[u8; 32]]) {
    for block in blocks {
        for (lane, bytes) in lanes.iter_mut().zip(block.as_chunks::<8>().0) {
            *lane = (*lane ^ u64::from_le_bytes(*bytes))
                .rotate_left(29)
                .wrapping_mul(A);
        }
    }
}

#[inline]
fn remainder_hash(mut h: u64, rest: &[u8]) -> u64 {
    let (words, rest) = rest.as_chunks::<8>();
    for bytes in words {
        h = mix_word(h, u64::from_le_bytes(*bytes));
    }
    h ^ tail(rest).wrapping_mul(A)
}

fn avalanche(mut h: u64) -> u64 {
    h ^= h >> 29;
    h = h.wrapping_mul(0x165667b19e3779f9);
    h ^ (h >> 31)
}

#[inline(never)]
fn hash_bytes_long(bytes: &[u8], mut h: u64) -> u64 {
    if bytes.len() < 32 {
        // No full block precedes these two or three trailing words.
        h ^= const { mix_lanes(INITIAL_LANES) };
        h = mix_word(mix_word(h, word(bytes)), word(&bytes[8..]));
        let rest = if bytes.len() >= 24 {
            h = mix_word(h, word(&bytes[16..]));
            &bytes[24..]
        } else {
            &bytes[16..]
        };
        h ^= tail(rest).wrapping_mul(A);
    } else {
        // Four independent lanes consume every byte; equality still checks
        // the complete slice. Loads copy bytes safely, including unaligned input.
        let mut lanes = INITIAL_LANES;
        let (blocks, rest) = bytes.as_chunks::<32>();
        blocks_hash(&mut lanes, blocks);
        h = remainder_hash(h ^ mix_lanes(lanes), rest);
    }
    avalanche(h)
}

pub(crate) fn hash_bytes(bytes: &[u8]) -> u64 {
    let mut h = (bytes.len() as u64).wrapping_mul(A) ^ B;
    if bytes.len() <= 16 {
        h ^= if bytes.len() >= 8 {
            word(bytes).wrapping_mul(A)
                ^ word(&bytes[bytes.len() - 8..])
                    .rotate_left(27)
                    .wrapping_mul(B)
        } else {
            tail(bytes).wrapping_mul(B)
        };
        return avalanche(h);
    }
    hash_bytes_long(bytes, h)
}

/// Hash long input in the same lane order across arbitrary part boundaries.
pub(crate) fn hash_long_parts<'a>(len: usize, parts: impl IntoIterator<Item = &'a [u8]>) -> u64 {
    debug_assert!(len >= 32);
    let mut lanes = INITIAL_LANES;
    let mut pending = [0; 32];
    let mut filled = 0;
    for mut bytes in parts {
        if filled != 0 {
            let count = bytes.len().min(32 - filled);
            pending[filled..filled + count].copy_from_slice(&bytes[..count]);
            filled += count;
            if filled < 32 {
                continue;
            }
            blocks_hash(&mut lanes, std::slice::from_ref(&pending));
            bytes = &bytes[count..];
        }
        let (blocks, tail) = bytes.as_chunks::<32>();
        blocks_hash(&mut lanes, blocks);
        pending[..tail.len()].copy_from_slice(tail);
        filled = tail.len();
    }
    let h = (len as u64).wrapping_mul(A) ^ B ^ mix_lanes(lanes);
    avalanche(remainder_hash(h, &pending[..filled]))
}

#[cfg(test)]
#[test]
fn segmented_hash_matches_the_contiguous_kernel() {
    let bytes: Vec<_> = (0..1167).map(|i| (i * 13 + i / 7) as u8).collect();
    for size in [32, 33, 63, 64, 65, 257, 513, bytes.len()] {
        let bytes = &bytes[..size];
        let hash = hash_bytes(bytes);
        for first in 0..=size {
            let (left, right) = bytes.split_at(first);
            assert_eq!(hash_long_parts(size, [left, &[], right]), hash);
        }
        for width in 1..=64 {
            assert_eq!(hash_long_parts(size, bytes.chunks(width)), hash);
        }
    }
}
