//! TLS record primitives for targets outside the SSE2 implementation.
pub(super) mod aes;
#[cfg(target_arch = "aarch64")]
mod arm;
pub(super) mod chacha;

fn authenticate(actual: [u8; 16], expected: &[u8; 16], data: &mut [u8]) -> bool {
    // All tag bytes contribute before deciding whether to release plaintext.
    let valid = u128::from_le_bytes(actual) ^ u128::from_le_bytes(*expected) == 0;
    if !valid {
        data.fill(0);
    }
    valid
}

// Exercise the portable code on development machines too, including
// the common TLS 1.3 case where data includes an extra content byte.
#[cfg(test)]
mod tests {
    use super::super::{Aes, ChaCha, Cipher};
    use super::*;

    fn compare<C: Cipher, P: Cipher>(bytes: &[u8]) {
        let reference = C::new(bytes).unwrap();
        let other = P::new(bytes).unwrap();
        let plain: [u8; 16385] = core::array::from_fn(|i| (i ^ (i >> 6)) as u8);
        for n in (0usize..=260).chain([447, 448, 449, 4095, 4096, 4097, 16383, 16384, 16385]) {
            let nonce = (((n as u128) << 64) | 1).to_be_bytes();
            let aad = (n as u128).to_le_bytes();
            let mut a = [0; 16385];
            let mut b = [0; 16385];
            let size = n.saturating_sub(1);
            if n > 0 {
                a[size] = 23;
                b[size] = 23;
            }
            let tag = reference.seal(nonce, aad, 5, &plain[..size], &mut a[..n]);
            assert_eq!(other.seal(nonce, aad, 5, &plain[..size], &mut b[..n]), tag);
            assert_eq!(a[..n], b[..n]);
            assert!(other.open(nonce, aad, 5, &mut b[..n], &tag));
            assert_eq!(b[..size], plain[..size]);
            if n > 0 {
                assert_eq!(b[size], 23);
            }
            let mut bad = tag;
            bad[n % 16] ^= 1;
            assert!(!other.open(nonce, aad, 5, &mut a[..n], &bad));
            assert!(a[..n].iter().all(|&x| x == 0));
        }
    }

    #[test]
    fn portable_matches_selected() {
        let bytes = core::array::from_fn::<_, 32, _>(|i| (i * 19) as u8);
        compare::<Aes<16>, aes::Key<16>>(&bytes[..16]);
        compare::<Aes<32>, aes::Key<32>>(&bytes);
        compare::<ChaCha, chacha::Key>(&bytes);
    }
}
