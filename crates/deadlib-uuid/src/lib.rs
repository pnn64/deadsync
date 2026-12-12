//! Random and name-based identifiers for profiles and judgment palettes.
//! The wire form is always 36 lowercase ASCII bytes, including four dashes.

// Share the OS bindings without linking the thread RNG into UUID-only builds.
#[path = "../../deadlib-random/src/entropy.rs"]
mod random;
const FAILURE: &str = "could not retrieve random bytes for uuid";
mod sha1;

use std::fmt;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Uuid([u8; 16]);

impl Uuid {
    pub const fn from_u128(n: u128) -> Self {
        Self(n.to_be_bytes())
    }

    /// Request a fresh OS draw for each ID. Never substitute a predictable ID
    /// if the operating system cannot provide random bytes.
    #[inline]
    pub fn new_v4() -> Self {
        let mut bytes = [0; 16];
        random::fill(&mut bytes);
        Self::from_random(bytes)
    }

    #[inline]
    fn from_random(bytes: [u8; 16]) -> Self {
        // Preserve the original native-endian random integer conversion.
        Self::versioned(u128::from_ne_bytes(bytes).to_be_bytes(), 4)
    }

    /// Hash the namespace in network byte order followed by the exact name.
    #[inline]
    pub fn new_v5(namespace: &Self, name: &[u8]) -> Self {
        Self::versioned(sha1::digest::<false>(&namespace.0, name), 5)
    }

    /// Equivalent to new_v5(namespace, &name.to_ascii_lowercase()) without
    /// allocating a temporary string. Non-ASCII bytes pass through unchanged.
    #[inline]
    pub fn new_v5_ascii_lowercase(namespace: &Self, name: &[u8]) -> Self {
        Self::versioned(sha1::digest::<true>(&namespace.0, name), 5)
    }

    #[inline]
    fn versioned(mut bytes: [u8; 16], version: u8) -> Self {
        bytes[6] = (bytes[6] & 0x0f) | (version << 4);
        bytes[8] = (bytes[8] & 0x3f) | 0x80;
        Self(bytes)
    }

    #[inline]
    fn encode(self) -> [u8; 36] {
        const PAIRS: [[u8; 2]; 256] = {
            let hex = b"0123456789abcdef";
            let mut table = [[0; 2]; 256];
            let mut i = 0;
            while i < 256 {
                table[i] = [hex[i >> 4], hex[i & 15]];
                i += 1;
            }
            table
        };
        let mut buf = [b'-'; 36];
        for (byte, pos) in self
            .0
            .into_iter()
            .zip([0, 2, 4, 6, 9, 11, 14, 16, 19, 21, 24, 26, 28, 30, 32, 34])
        {
            buf[pos..pos + 2].copy_from_slice(&PAIRS[byte as usize]);
        }
        buf
    }

    #[inline]
    pub fn into_string(self) -> String {
        // SAFETY: encode emits only hexadecimal ASCII digits and '-'.
        unsafe { String::from_utf8_unchecked(self.encode().to_vec()) }
    }
}

impl fmt::Display for Uuid {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        // SAFETY: the same fixed ASCII representation as into_string.
        let bytes = self.encode();
        f.write_str(unsafe { std::str::from_utf8_unchecked(&bytes) })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const DNS: Uuid = Uuid::from_u128(0x6ba7b810_9dad_11d1_80b4_00c04fd430c8);

    #[test]
    fn canonical_format_covers_every_byte_in_every_position() {
        for byte in 0..=255u8 {
            let id = Uuid([byte; 16]);
            let pair = format!("{byte:02x}");
            let part = pair.repeat(2);
            let expected = format!("{part}{part}-{part}-{part}-{part}-{part}{part}{part}");
            assert_eq!(id.into_string(), expected);
            assert_eq!(id.to_string(), expected);
        }
        assert_eq!(DNS.into_string(), "6ba7b810-9dad-11d1-80b4-00c04fd430c8");
    }

    #[test]
    fn v4_keeps_all_random_bits_except_version_and_variant() {
        for n in 0..=255u8 {
            let mut expected = std::array::from_fn(|i| n.wrapping_add(i as u8));
            let bytes = u128::from_be_bytes(expected).to_ne_bytes();
            expected[6] = 0x40 | (expected[6] & 15);
            expected[8] = 0x80 | (expected[8] & 63);
            assert_eq!(Uuid::from_random(bytes).0, expected);
        }
        let a = Uuid::new_v4();
        let b = Uuid::new_v4();
        assert_ne!(a, b);
        for id in [a, b] {
            assert_eq!(id.0[6] >> 4, 4);
            assert_eq!(id.0[8] >> 6, 2);
        }
    }

    #[test]
    fn v5_standard_vector_and_padding_boundaries() {
        assert_eq!(
            Uuid::new_v5(&DNS, b"www.widgets.com").into_string(),
            "21f7f8de-8051-5b89-8680-0195ef798b6a"
        );
        // Reference values generated independently with Python uuid.uuid5.
        // Include the namespace when locating the 56- and 64-byte boundaries.
        for (n, expected) in [
            (0, "4ebd0208-8328-5d69-8c44-ec50939c0967"),
            (16, "74a766bc-7b7e-5aaf-bd38-4a1f4d4a87d8"),
            (39, "5824f981-4282-59d4-9716-acb6d741350e"),
            (40, "39f39c20-db47-5131-8879-62f8f67f9014"),
            (47, "660c273c-8a00-5941-b6f4-8d0afed88966"),
            (48, "7280cc42-274a-5c4a-91fc-ae23f853eeb7"),
            (103, "1cf1b329-74b7-50b0-a819-28e28c61c775"),
            (104, "31477a3f-211d-5651-b3ce-be7c82999e70"),
            (111, "5a333448-30c7-569b-ab96-842bddfbe8ca"),
            (112, "ab683ad5-4de4-5faf-bf37-0788e34176da"),
            (1024, "a3751b48-bc5f-5cf7-ac65-f2cf582666ba"),
        ] {
            assert_eq!(
                Uuid::new_v5(&DNS, &[b'a'; 1024][..n]).into_string(),
                expected
            );
            assert_eq!(
                Uuid::new_v5_ascii_lowercase(&DNS, &[b'A'; 1024][..n]).into_string(),
                expected
            );
        }
    }

    #[test]
    fn folded_v5_changes_only_ascii_capitals() {
        let bytes: [u8; 512] = std::array::from_fn(|i| i as u8);
        for n in 0..=bytes.len() {
            let name = &bytes[..n];
            assert_eq!(
                Uuid::new_v5_ascii_lowercase(&DNS, name),
                Uuid::new_v5(&DNS, &name.to_ascii_lowercase())
            );
        }
    }
}
