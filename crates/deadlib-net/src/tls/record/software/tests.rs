//! Independent arithmetic checks plus forced record paths on modern hosts.
use super::super::super::Cipher;
use super::super::super::field::subword;
use super::*;

// SP 800-38D section 6.3, bit at a time in the wire representation.
fn reference(h: u128, x: u128) -> u128 {
    let mut v = h;
    let mut z = 0;
    for i in (0..128).rev() {
        if x >> i & 1 != 0 {
            z ^= v;
        }
        v = if v & 1 == 0 {
            v >> 1
        } else {
            (v >> 1) ^ 0xe1000000000000000000000000000000
        };
    }
    z
}

#[test]
fn ghash_carries_and_reduction() {
    let mut state = 0x9ba5eeee532c6cc887092a44db4f6397u128;
    let mut next = || {
        state ^= state << 17;
        state ^= state >> 29;
        state ^= state << 65;
        state
    };
    for h in [0, 1, u128::MAX, 0xaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa]
        .into_iter()
        .chain((0..128).map(|i| 1 << i))
        .chain(core::array::from_fn::<_, 64, _>(|_| next()))
    {
        let shifted =
            (h << 1) ^ (0u128.wrapping_sub(h >> 127) & 0xc2000000000000000000000000000001);
        for x in [
            0,
            1,
            u128::MAX,
            0x11111111111111111111111111111111,
            next(),
            next(),
        ] {
            let expected = reference(h, x);
            assert_eq!(ghash::mul(shifted, x), expected);
            if is_x86_feature_detected!("ssse3") {
                // SAFETY: checked at runtime.
                unsafe {
                    let rows = ghash::rows(load(&shifted.to_le_bytes()));
                    assert_eq!(ghash::shuffled(&rows, x), expected);
                }
            }
        }
    }
}

#[test]
fn substitution_matches_field_inverse_and_affine_map() {
    fn mul(mut x: u8, mut y: u8) -> u8 {
        let mut out = 0;
        for _ in 0..8 {
            if y & 1 != 0 {
                out ^= x;
            }
            x = if x & 0x80 == 0 {
                x << 1
            } else {
                (x << 1) ^ 0x1b
            };
            y >>= 1;
        }
        out
    }
    for x in 0..=u8::MAX {
        let inv = (1..=u8::MAX).find(|&y| mul(x, y) == 1).unwrap_or(0);
        let b = (1..=4).fold(inv ^ 0x63, |v, n| v ^ inv.rotate_left(n));
        assert_eq!(
            subword(u32::from_le_bytes([x; 4])),
            u32::from_le_bytes([b; 4])
        );
    }
}

fn compare<const K: usize>() {
    type Run<const K: usize> = fn(&Key<K>, [u8; 16], [u8; 16], usize, &mut [u8]) -> V;
    let bytes = core::array::from_fn::<_, K, _>(|i| (i * 13) as u8);
    let default = Key::<K>::new(&bytes).unwrap();
    let soft = expand(&bytes);
    // Longest bounded ciphertext after the tag. A valid tag still
    // requires the record layer to reject this plaintext as oversized.
    const LAST: usize = super::super::super::MAX_PAYLOAD - 1 - 16;
    let input: [u8; LAST] = core::array::from_fn(|i| (i ^ (i >> 8)) as u8);
    for n in (0..=256).chain([
        511, 512, 513, 4079, 4080, 4081, 16383, 16384, 16385, 16496, 16497, LAST,
    ]) {
        let nonce = (((n as u128) << 64) | 1).to_be_bytes();
        let aad = (n as u128).to_le_bytes();
        let mut reference = [0; LAST];
        let tag = default.seal(nonce, aad, 5, &input[..n], &mut reference[..n]);
        let check = |seal: Run<K>, open: Run<K>, key: &Key<K>| {
            let mut out = input;
            let mut actual = [0; 16];
            store(&mut actual, seal(key, nonce, aad, 5, &mut out[..n]));
            assert_eq!(actual, tag);
            assert_eq!(out[..n], reference[..n]);
            store(&mut actual, open(key, nonce, aad, 5, &mut out[..n]));
            assert_eq!(actual, tag);
            assert_eq!(out[..n], input[..n]);
        };
        // SAFETY: the baseline uses SSE2. The other paths below run
        // only with the corresponding features and key representation.
        check(
            |k, n, a, l, b| unsafe { crypt::<K, false, false, false, false>(k, n, a, l, b) },
            |k, n, a, l, b| unsafe { crypt::<K, true, false, false, false>(k, n, a, l, b) },
            &soft,
        );
        if is_x86_feature_detected!("ssse3") {
            check(
                |k, n, a, l, b| unsafe { shuffle::<K, false>(k, n, a, l, b) },
                |k, n, a, l, b| unsafe { shuffle::<K, true>(k, n, a, l, b) },
                &soft,
            );
            if is_x86_feature_detected!("pclmulqdq") {
                check(
                    |k, n, a, l, b| unsafe { clmul::<K, false>(k, n, a, l, b) },
                    |k, n, a, l, b| unsafe { clmul::<K, true>(k, n, a, l, b) },
                    &soft,
                );
            }
            if is_x86_feature_detected!("aes") {
                check(
                    |k, n, a, l, b| unsafe { aes::<K, false>(k, n, a, l, b) },
                    |k, n, a, l, b| unsafe { aes::<K, true>(k, n, a, l, b) },
                    &default,
                );
            }
        }
    }
}

#[test]
fn fallback_records_match_default() {
    compare::<16>();
    compare::<32>();
}
