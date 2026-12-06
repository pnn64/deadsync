use std::arch::aarch64::{__crc32b, __crc32d, __crc32h, __crc32w};

#[inline]
pub(super) fn hash(bytes: &[u8]) -> Option<u32> {
    if std::arch::is_aarch64_feature_detected!("crc") {
        // SAFETY: the hardware CRC extension is available. All input
        // loads below use complete, checked little-endian arrays.
        Some(unsafe { crc(!0, bytes) })
    } else {
        None
    }
}

#[target_feature(enable = "crc")]
unsafe fn crc(mut state: u32, bytes: &[u8]) -> u32 {
    // These are the IEEE CRC instructions, not the CRC32C variants.
    let (words, mut tail) = bytes.as_chunks::<8>();
    for &word in words {
        state = __crc32d(state, u64::from_le_bytes(word));
    }
    if let Some((word, rest)) = tail.split_first_chunk::<4>() {
        state = __crc32w(state, u32::from_le_bytes(*word));
        tail = rest;
    }
    if let Some((word, rest)) = tail.split_first_chunk::<2>() {
        state = __crc32h(state, u16::from_le_bytes(*word));
        tail = rest;
    }
    if let Some(&byte) = tail.first() {
        state = __crc32b(state, byte);
    }
    state
}
