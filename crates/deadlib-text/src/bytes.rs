//! Byte scanning for parser and search hot paths.
//!
//! The first block is always handled inline, including short slices. Bulk
//! x86 scans use AVX2 only after a cached CPU/OS capability check. All loads
//! remain inside the supplied slice, including overlapping tails. Portable
//! word masks and AArch64 NEON provide the same exact byte offsets.
use core::iter::FusedIterator;

const LOW: u64 = 0x7f7f_7f7f_7f7f_7f7f;
const HIGH: u64 = !LOW;

#[inline(always)]
fn word_mask<const N: usize>(word: u64, needles: [u8; N]) -> u64 {
    let mut mask = 0;
    for needle in needles {
        let diff = word ^ u64::from_le_bytes([needle; 8]);
        // Unlike subtraction's any-zero test, this has no cross-lane
        // false positives, so it works for reverse and all-match scans too.
        mask |= !(diff | ((diff & LOW) + LOW)) & HIGH;
    }
    mask
}

#[inline(always)]
fn compact8(mask: u64) -> u8 {
    (((mask >> 7) & 0x0101_0101_0101_0101).wrapping_mul(0x0102_0408_1020_4080) >> 56) as u8
}

#[inline(always)]
fn word_at(bytes: &[u8], at: usize) -> u64 {
    // Callers only request a full eight-byte word.
    u64::from_le_bytes(bytes[at..at + 8].try_into().unwrap())
}

#[inline(always)]
fn matches_byte<const N: usize>(byte: u8, needles: [u8; N]) -> bool {
    let mut yes = false;
    for needle in needles {
        yes |= byte == needle;
    }
    yes
}

#[cfg(all(
    target_arch = "aarch64",
    target_feature = "neon",
    target_endian = "little"
))]
mod neon;
#[cfg(all(
    any(target_arch = "x86_64", target_arch = "x86"),
    target_feature = "sse2"
))]
mod x86;

// Always called with a complete 16-byte readable block.
#[inline(always)]
fn mask16<const N: usize>(bytes: &[u8], at: usize, needles: [u8; N]) -> u16 {
    #[cfg(all(
        any(target_arch = "x86_64", target_arch = "x86"),
        target_feature = "sse2"
    ))]
    {
        return x86::mask16(bytes, at, needles);
    }
    #[cfg(all(
        target_arch = "aarch64",
        target_feature = "neon",
        target_endian = "little"
    ))]
    {
        return neon::mask16(bytes, at, needles);
    }
    #[cfg(not(any(
        all(
            any(target_arch = "x86_64", target_arch = "x86"),
            target_feature = "sse2"
        ),
        all(
            target_arch = "aarch64",
            target_feature = "neon",
            target_endian = "little"
        )
    )))]
    {
        u16::from(compact8(word_mask(word_at(bytes, at), needles)))
            | (u16::from(compact8(word_mask(word_at(bytes, at + 8), needles))) << 8)
    }
}

/// First occurrence of one of the given bytes. An empty needle set never
/// matches; duplicate needles do not duplicate results.
#[inline(always)]
#[must_use]
pub fn find_any<const N: usize>(needles: [u8; N], bytes: &[u8]) -> Option<usize> {
    let len = bytes.len();
    if N == 0 {
        return None;
    }
    if len < 8 {
        return bytes.iter().position(|&b| matches_byte(b, needles));
    }
    if len < 16 {
        let first = word_mask(word_at(bytes, 0), needles);
        if first != 0 {
            return Some((first.trailing_zeros() / 8) as usize);
        }
        let at = len - 8;
        let last = word_mask(word_at(bytes, at), needles);
        return (last != 0).then(|| at + (last.trailing_zeros() / 8) as usize);
    }
    let first = mask16(bytes, 0, needles);
    if first != 0 {
        return Some(first.trailing_zeros() as usize);
    }
    let mut at = 16;
    #[cfg(all(
        any(target_arch = "x86_64", target_arch = "x86"),
        target_feature = "sse2"
    ))]
    if len >= 256 {
        // Delimiters near the beginning of a large remaining slice need
        // no feature dispatch or out-of-line bulk search.
        let second = mask16(bytes, 16, needles);
        if second != 0 {
            return Some(16 + second.trailing_zeros() as usize);
        }
        at = 32;
        if x86::has_avx2() {
            // SAFETY: the cached capability test includes AVX OS state support.
            return unsafe { x86::find_avx2(&bytes[at..], needles) }.map(|i| at + i);
        }
    }
    while at + 16 <= len {
        let mask = mask16(bytes, at, needles);
        if mask != 0 {
            return Some(at + mask.trailing_zeros() as usize);
        }
        at += 16;
    }
    if at < len {
        let tail = len - 16;
        let mask = mask16(bytes, tail, needles);
        if mask != 0 {
            return Some(tail + mask.trailing_zeros() as usize);
        }
    }
    None
}

#[inline(always)]
#[must_use]
pub fn find(needle: u8, bytes: &[u8]) -> Option<usize> {
    find_any([needle], bytes)
}
#[inline(always)]
#[must_use]
pub fn find2(a: u8, b: u8, bytes: &[u8]) -> Option<usize> {
    find_any([a, b], bytes)
}
#[inline(always)]
#[must_use]
pub fn find3(a: u8, b: u8, c: u8, bytes: &[u8]) -> Option<usize> {
    find_any([a, b, c], bytes)
}

/// Last occurrence of a byte.
#[inline(always)]
#[must_use]
pub fn rfind(needle: u8, bytes: &[u8]) -> Option<usize> {
    let len = bytes.len();
    if len < 8 {
        return bytes.iter().rposition(|&byte| byte == needle);
    }
    if len < 16 {
        let at = len - 8;
        let mask = word_mask(word_at(bytes, at), [needle]);
        if mask != 0 {
            return Some(at + (63 - mask.leading_zeros()) as usize / 8);
        }
        let mask = word_mask(word_at(bytes, 0), [needle]);
        return (mask != 0).then(|| (63 - mask.leading_zeros()) as usize / 8);
    }
    let mut at = len - 16;
    let mask = mask16(bytes, at, [needle]);
    if mask != 0 {
        return Some(at + 15 - mask.leading_zeros() as usize);
    }
    #[cfg(all(
        any(target_arch = "x86_64", target_arch = "x86"),
        target_feature = "sse2"
    ))]
    if len >= 256 {
        at -= 16;
        let second = mask16(bytes, at, [needle]);
        if second != 0 {
            return Some(at + 15 - second.leading_zeros() as usize);
        }
        if x86::has_avx2() {
            // SAFETY: checked AVX2 and OS state support.
            return unsafe { x86::rfind_avx2(&bytes[..at], needle) };
        }
    }
    while at >= 16 {
        at -= 16;
        let mask = mask16(bytes, at, [needle]);
        if mask != 0 {
            return Some(at + 15 - mask.leading_zeros() as usize);
        }
    }
    if at != 0 {
        let mask = mask16(bytes, 0, [needle]);
        if mask != 0 {
            return Some(15 - mask.leading_zeros() as usize);
        }
    }
    None
}

// A partial block uses only bytes inside the slice.
#[inline(always)]
fn tail_mask<const N: usize>(bytes: &[u8], needles: [u8; N]) -> u16 {
    let mut mask = 0u16;
    let mut start = 0;
    if bytes.len() >= 8 {
        mask = u16::from(compact8(word_mask(word_at(bytes, 0), needles)));
        start = 8;
    }
    for (i, &b) in bytes[start..].iter().enumerate() {
        mask |= u16::from(matches_byte(b, needles)) << (start + i);
    }
    mask
}

/// All matching offsets in increasing order. Retains a complete block's
/// mask across calls, so dense delimiters are not searched repeatedly.
#[derive(Clone)]
pub struct Matches<'a, const N: usize> {
    bytes: &'a [u8],
    needles: [u8; N],
    next: usize,
    base: usize,
    pending: u32,
}
impl<const N: usize> Iterator for Matches<'_, N> {
    type Item = usize;
    #[inline(always)]
    fn next(&mut self) -> Option<usize> {
        while self.pending == 0 {
            if self.next >= self.bytes.len() || N == 0 {
                return None;
            }
            self.base = self.next;
            if self.next != 0 && self.bytes.len() - self.next >= 32 {
                self.pending = u32::from(mask16(self.bytes, self.next, self.needles))
                    | (u32::from(mask16(self.bytes, self.next + 16, self.needles)) << 16);
                self.next += 32;
            } else if self.bytes.len() - self.next >= 16 {
                self.pending = u32::from(mask16(self.bytes, self.next, self.needles));
                self.next += 16;
            } else {
                self.pending = u32::from(tail_mask(&self.bytes[self.next..], self.needles));
                self.next = self.bytes.len();
            }
        }
        let bit = self.pending.trailing_zeros() as usize;
        self.pending &= self.pending - 1;
        Some(self.base + bit)
    }
    fn size_hint(&self) -> (usize, Option<usize>) {
        let pending = self.pending.count_ones() as usize;
        (pending, Some(pending + self.bytes.len() - self.next))
    }
    #[inline]
    fn count(self) -> usize {
        self.pending.count_ones() as usize + count_any(self.needles, &self.bytes[self.next..])
    }
}
impl<const N: usize> FusedIterator for Matches<'_, N> {}

#[inline(always)]
pub const fn matches_any<const N: usize>(needles: [u8; N], bytes: &[u8]) -> Matches<'_, N> {
    Matches {
        bytes,
        needles,
        next: 0,
        base: 0,
        pending: 0,
    }
}
#[inline(always)]
pub const fn matches(needle: u8, bytes: &[u8]) -> Matches<'_, 1> {
    matches_any([needle], bytes)
}
#[inline(always)]
pub const fn matches2(a: u8, b: u8, bytes: &[u8]) -> Matches<'_, 2> {
    matches_any([a, b], bytes)
}

#[inline]
fn count_any<const N: usize>(needles: [u8; N], bytes: &[u8]) -> usize {
    if N == 0 {
        return 0;
    }
    #[cfg(all(
        any(target_arch = "x86_64", target_arch = "x86"),
        target_feature = "sse2"
    ))]
    if bytes.len() >= 256 && x86::has_avx2_popcnt() {
        // SAFETY: both features and AVX OS support were checked.
        return unsafe { x86::count_avx2(bytes, needles) };
    }
    let mut total = 0;
    let mut at = 0;
    while at + 16 <= bytes.len() {
        total += mask16(bytes, at, needles).count_ones() as usize;
        at += 16;
    }
    total + tail_mask(&bytes[at..], needles).count_ones() as usize
}

#[inline]
#[must_use]
pub fn count(needle: u8, bytes: &[u8]) -> usize {
    count_any([needle], bytes)
}

// For any needle length 2..=16, overlapping first/last words cover the
// whole needle without reading extra bytes or calling dynamic memcmp.
struct ShortNeedle {
    len: usize,
    prefix: u64,
    suffix: u64,
}
impl ShortNeedle {
    #[inline]
    fn new(needle: &[u8]) -> Self {
        let len = needle.len();
        let width = if len >= 8 {
            8
        } else if len >= 4 {
            4
        } else {
            2
        };
        let mut prefix = [0; 8];
        let mut suffix = [0; 8];
        prefix[..width].copy_from_slice(&needle[..width]);
        suffix[..width].copy_from_slice(&needle[len - width..]);
        Self {
            len,
            prefix: u64::from_le_bytes(prefix),
            suffix: u64::from_le_bytes(suffix),
        }
    }
    #[inline(always)]
    fn matches(&self, bytes: &[u8], at: usize) -> bool {
        let len = self.len;
        if len >= 8 {
            word_at(bytes, at) == self.prefix && word_at(bytes, at + len - 8) == self.suffix
        } else if len >= 4 {
            let first = u32::from_le_bytes(bytes[at..at + 4].try_into().unwrap());
            let last = u32::from_le_bytes(bytes[at + len - 4..at + len].try_into().unwrap());
            first == self.prefix as u32 && last == self.suffix as u32
        } else {
            let first = u16::from_le_bytes(bytes[at..at + 2].try_into().unwrap());
            let last = u16::from_le_bytes(bytes[at + len - 2..at + len].try_into().unwrap());
            first == self.prefix as u16 && last == self.suffix as u16
        }
    }
}

/// Find a short (at most 16-byte) exact substring. The bounded needle
/// length keeps a three-byte prefilter linear even on dense near matches.
/// An empty needle matches at zero.
#[inline]
#[must_use]
pub fn find_short(bytes: &[u8], needle: &[u8]) -> Option<usize> {
    assert!(needle.len() <= 16, "short needle exceeds 16 bytes");
    let Some((&first, rest)) = needle.split_first() else {
        return Some(0);
    };
    if rest.is_empty() {
        return find(first, bytes);
    }
    let starts = bytes.len().checked_sub(needle.len())? + 1;
    let last = needle.len() - 1;
    let mid = last - 1;
    let pattern = ShortNeedle::new(needle);
    let mut at = 0;
    if starts >= 16 {
        let mut mask = mask16(bytes, 0, [first]) & mask16(bytes, last, [needle[last]]);
        if last > 1 {
            mask &= mask16(bytes, mid, [needle[mid]]);
        }
        while mask != 0 {
            let pos = mask.trailing_zeros() as usize;
            if last == 1 || pattern.matches(bytes, pos) {
                return Some(pos);
            }
            mask &= mask - 1;
        }
        at = 16;
    }
    #[cfg(all(
        any(target_arch = "x86_64", target_arch = "x86"),
        target_feature = "sse2"
    ))]
    if starts - at >= 256 && x86::has_avx2() {
        // SAFETY: AVX2 and complete candidate windows were verified.
        return unsafe { x86::find_short_avx2(&bytes[at..], needle, &pattern, starts - at) }
            .map(|i| at + i);
    }
    // All shifted loads are bounded by the last valid candidate byte.
    while at + 16 <= starts {
        let mut mask = mask16(bytes, at, [first])
            & mask16(bytes, at + last, [needle[last]])
            & mask16(bytes, at + mid, [needle[mid]]);
        while mask != 0 {
            let pos = at + mask.trailing_zeros() as usize;
            if last == 1 || pattern.matches(bytes, pos) {
                return Some(pos);
            }
            mask &= mask - 1;
        }
        at += 16;
    }
    while at < starts {
        if bytes[at] == first && bytes[at + last] == needle[last] && pattern.matches(bytes, at) {
            return Some(at);
        }
        at += 1;
    }
    None
}
