//! Shared scanning for JSON strings: quote, backslash, or an ASCII control.

#[inline]
pub(super) fn special(byte: u8) -> bool {
    byte < 0x20 || matches!(byte, b'"' | b'\\')
}

/// Exact delimiter mask for a complete block, used by the escaped writer
/// to consume every match without rescanning the remaining string.
#[inline]
pub(super) fn special_mask16(block: &[u8; 16]) -> u16 {
    #[cfg(target_arch = "x86_64")]
    {
        use core::arch::x86_64::*;
        // SAFETY: SSE2 is baseline x86-64 and this is a full 16-byte block.
        unsafe {
            let b = _mm_loadu_si128(block.as_ptr().cast());
            let control = _mm_cmpeq_epi8(_mm_min_epu8(b, _mm_set1_epi8(31)), b);
            let matched = _mm_or_si128(
                control,
                _mm_or_si128(
                    _mm_cmpeq_epi8(b, _mm_set1_epi8(b'"' as i8)),
                    _mm_cmpeq_epi8(b, _mm_set1_epi8(b'\\' as i8)),
                ),
            );
            _mm_movemask_epi8(matched) as u16
        }
    }
    #[cfg(not(target_arch = "x86_64"))]
    {
        let mut mask = 0u16;
        for (i, &byte) in block.iter().enumerate() {
            mask |= u16::from(special(byte)) << i;
        }
        mask
    }
}

/// Every returned delimiter is ASCII, so both adjacent runs of validated
/// UTF-8 can be copied without splitting a Unicode scalar.
#[inline]
pub(super) fn first_special(bytes: &[u8]) -> usize {
    if bytes.first().is_none_or(|&b| special(b)) {
        return 0;
    }
    #[cfg(target_arch = "x86_64")]
    if bytes.len() >= 16 {
        // SSE2 is part of the x86-64 baseline. The loop never reads beyond
        // the input and therefore also works at a page boundary.
        return unsafe { sse2(bytes) };
    }
    portable(bytes)
}

#[cfg(target_arch = "x86_64")]
#[inline]
unsafe fn sse2(bytes: &[u8]) -> usize {
    use core::arch::x86_64::*;
    let (blocks, tail) = bytes.as_chunks::<16>();
    // SAFETY: x86-64 always has SSE2, and each unaligned load is one full block.
    unsafe {
        let quote = _mm_set1_epi8(b'"' as i8);
        let slash = _mm_set1_epi8(b'\\' as i8);
        let limit = _mm_set1_epi8(31);
        for (i, block) in blocks.iter().enumerate() {
            let b = _mm_loadu_si128(block.as_ptr().cast());
            let control = _mm_cmpeq_epi8(_mm_min_epu8(b, limit), b);
            let matched = _mm_or_si128(
                control,
                _mm_or_si128(_mm_cmpeq_epi8(b, quote), _mm_cmpeq_epi8(b, slash)),
            );
            let mask = _mm_movemask_epi8(matched) as u32;
            if mask != 0 {
                return i * 16 + mask.trailing_zeros() as usize;
            }
        }
    }
    blocks.len() * 16 + portable(tail)
}

#[inline]
fn portable(bytes: &[u8]) -> usize {
    const ONES: u64 = 0x0101_0101_0101_0101;
    const HIGH: u64 = ONES << 7;
    let (blocks, tail) = bytes.as_chunks::<8>();
    for (i, block) in blocks.iter().enumerate() {
        let b = u64::from_le_bytes(*block);
        let q = b ^ (ONES * u64::from(b'"'));
        let s = b ^ (ONES * u64::from(b'\\'));
        let mask = ((b.wrapping_sub(ONES * 32) & !b)
            | (q.wrapping_sub(ONES) & !q)
            | (s.wrapping_sub(ONES) & !s))
            & HIGH;
        // A borrow across byte lanes can mark a subsequent byte, but cannot
        // precede the first real match, so trailing_zeros is exact.
        if mask != 0 {
            return i * 8 + mask.trailing_zeros() as usize / 8;
        }
    }
    blocks.len() * 8 + tail.iter().position(|&b| special(b)).unwrap_or(tail.len())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn escape_masks_are_exact_for_every_byte_and_lane() {
        for byte in 0..=u8::MAX {
            for lane in 0..16 {
                let mut block = [b'x'; 16];
                block[lane] = byte;
                assert_eq!(
                    special_mask16(&block),
                    if special(byte) { 1 << lane } else { 0 }
                );
            }
        }
        let block = [
            0, b'"', 0xff, b'\\', 31, 32, 127, 128, 0, b'x', b'"', 0x1f, b' ', b'\\', 0x80, 0,
        ];
        let expected = block
            .iter()
            .enumerate()
            .fold(0u16, |mask, (i, &b)| mask | (u16::from(special(b)) << i));
        assert_eq!(special_mask16(&block), expected);
    }

    #[test]
    fn scans_all_byte_values_lengths_and_alignments() {
        let mut input = [b'a'; 144];
        for offset in 0..16 {
            for len in 0usize..=128 {
                for marker in [0, 1, 31, 32, b'"', b'\\', 127, 128, 255] {
                    let at = len.saturating_sub(1) / 2;
                    input[offset + at] = marker;
                    let bytes = &input[offset..offset + len];
                    let expected = bytes
                        .iter()
                        .position(|&b| special(b))
                        .unwrap_or(bytes.len());
                    assert_eq!(portable(bytes), expected);
                    assert_eq!(first_special(bytes), expected);
                    input[offset + at] = b'a';
                }
            }
        }
        for marker in 0..=255 {
            input[15] = marker;
            assert_eq!(
                first_special(&input),
                if special(marker) { 15 } else { input.len() }
            );
        }
    }
}
