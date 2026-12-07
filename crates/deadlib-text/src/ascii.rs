use core::cmp::Ordering;

const LOWER: [u8; 256] = {
    let mut lower = [0; 256];
    let mut i = 0;
    while i < 256 {
        lower[i] = (i as u8).to_ascii_lowercase();
        i += 1;
    }
    lower
};

/// Compare bytes lexicographically after folding ASCII letters to lowercase.
#[inline]
#[must_use]
pub fn cmp_ignore_ascii_case(left: &str, right: &str) -> Ordering {
    let left = left.as_bytes();
    let right = right.as_bytes();
    let shared = left.len().min(right.len());
    if shared >= 16 {
        return cmp_long(left, right, shared);
    }
    for (&a, &b) in left.iter().zip(right) {
        let order = LOWER[a as usize].cmp(&LOWER[b as usize]);
        if order != Ordering::Equal {
            return order;
        }
    }
    left.len().cmp(&right.len())
}

#[cold]
fn cmp_long(left: &[u8], right: &[u8], shared: usize) -> Ordering {
    let (left_blocks, left_tail) = left[..shared].as_chunks::<8>();
    let (right_blocks, right_tail) = right[..shared].as_chunks::<8>();
    for (a, b) in left_blocks.iter().zip(right_blocks) {
        if a == b {
            continue;
        }
        for (&a, &b) in a.iter().zip(b) {
            let order = LOWER[a as usize].cmp(&LOWER[b as usize]);
            if order != Ordering::Equal {
                return order;
            }
        }
    }
    for (&a, &b) in left_tail.iter().zip(right_tail) {
        let order = LOWER[a as usize].cmp(&LOWER[b as usize]);
        if order != Ordering::Equal {
            return order;
        }
    }
    left.len().cmp(&right.len())
}

/// Search bytes with ASCII case folding. An empty needle always matches.
#[inline]
#[must_use]
pub fn contains_ignore_ascii_case(haystack: &[u8], needle: &[u8]) -> bool {
    let Some((&first, rest)) = needle.split_first() else {
        return true;
    };
    let Some(last_start) = haystack.len().checked_sub(needle.len()) else {
        return false;
    };
    let lower = first.to_ascii_lowercase();
    let upper = first.to_ascii_uppercase();
    if rest.is_empty() {
        return if lower == upper {
            crate::bytes::find(lower, haystack).is_some()
        } else {
            crate::bytes::find2(lower, upper, haystack).is_some()
        };
    }
    if last_start < 7 {
        return haystack.windows(needle.len()).any(|window| {
            ((window[0] == lower) | (window[0] == upper)) && window[1..].eq_ignore_ascii_case(rest)
        });
    }
    let fold = if first.is_ascii_alphabetic() { 0x20 } else { 0 };
    contains_long(haystack, rest, last_start, first | fold, fold)
}

fn contains_long(haystack: &[u8], rest: &[u8], last_start: usize, first: u8, fold: u8) -> bool {
    const LOW_BITS: u64 = 0x7f7f_7f7f_7f7f_7f7f;
    const HIGH_BITS: u64 = !LOW_BITS;
    let first = u64::from_le_bytes([first; 8]);
    let fold = u64::from_le_bytes([fold; 8]);
    let (blocks, tail) = haystack[..=last_start].as_chunks::<8>();
    for (i, &block) in blocks.iter().enumerate() {
        let diff = (u64::from_le_bytes(block) | fold) ^ first;
        // Adding to each seven-bit lane sets its high bit exactly when it is
        // nonzero. The original high bit rules out the remaining nonzero lanes.
        let mut matches = !(diff | ((diff & LOW_BITS) + LOW_BITS)) & HIGH_BITS;
        while matches != 0 {
            let start = i * 8 + (matches.trailing_zeros() / 8) as usize;
            if haystack[start + 1..start + 1 + rest.len()].eq_ignore_ascii_case(rest) {
                return true;
            }
            matches &= matches - 1;
        }
    }
    let offset = blocks.len() * 8;
    tail.iter().enumerate().any(|(i, &byte)| {
        byte | fold as u8 == first as u8
            && haystack[offset + i + 1..offset + i + 1 + rest.len()].eq_ignore_ascii_case(rest)
    })
}

/// Parse one or more ASCII decimal digits, accepting leading zeroes.
#[inline]
#[must_use]
pub fn parse_ascii_u32(bytes: &[u8]) -> Option<u32> {
    match *bytes {
        [] => None,
        [a] => digit(a),
        [a, b] => Some(digit(a)? * 10 + digit(b)?),
        [a, b, c] => Some(digit(a)? * 100 + digit(b)? * 10 + digit(c)?),
        [a, b, c, d] => digits4([a, b, c, d]),
        _ => parse_long(bytes),
    }
}

#[inline]
fn digit(byte: u8) -> Option<u32> {
    let digit = byte.wrapping_sub(b'0');
    (digit <= 9).then_some(u32::from(digit))
}

#[inline]
fn digits4(bytes: [u8; 4]) -> Option<u32> {
    let word = u32::from_le_bytes(bytes);
    let digits = word.wrapping_sub(0x3030_3030);
    // Valid lanes cause neither a borrow from '0' nor a carry from '9'.
    // The first invalid lane therefore always sets a high bit in one check.
    if (digits | word.wrapping_add(0x4646_4646)) & 0x8080_8080 != 0 {
        return None;
    }
    let pairs = (digits & 0x00ff_00ff) * 10 + ((digits >> 8) & 0x00ff_00ff);
    Some((pairs & 0xffff) * 100 + (pairs >> 16))
}

fn parse_long(bytes: &[u8]) -> Option<u32> {
    let (leading, groups) = bytes.split_at(bytes.len() % 4);
    let mut value = if leading.is_empty() {
        0
    } else {
        parse_ascii_u32(leading)?
    };
    for &group in groups.as_chunks::<4>().0 {
        value = value.checked_mul(10_000)?.checked_add(digits4(group)?)?;
    }
    Some(value)
}
