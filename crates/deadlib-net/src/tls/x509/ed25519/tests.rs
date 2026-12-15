use super::scalar::digits;
use super::*;
fn hex(s: &str) -> Vec<u8> {
    (0..s.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&s[i..i + 2], 16).unwrap())
        .collect()
}
#[test]
fn rfc8032_empty() {
    let key = hex("d75a980182b10ab7d54bfed3c964073a0ee172f3daa62325af021a68f707511a");
    let sig = hex(
        "e5564300c360ac729086e2cc806e828a84877f1eb8e5d974d873e065224901555fb8821590a33bacc61e39701cf9b46bd25bf5f0595bbe24655141438e7a100b",
    );
    assert!(verify(&key, b"", &sig));
    let r: &[u8; 32] = sig[..32].try_into().unwrap();
    let s = scalar(sig[32..].try_into().unwrap()).unwrap();
    let k = reduce(deadlib_hash::sha512_parts(&[r, &key]));
    assert!(portable::check(key.as_slice().try_into().unwrap(), r, s, k));
}

#[test]
fn rfc8032_messages() {
    for (pk, msg, signature) in [
        (
            "3d4017c3e843895a92b70aa74d1b7ebc9c982ccf2ec4968cc0cd55f12af4660c",
            "72",
            "92a009a9f0d4cab8720e820b5f642540a2b27b5416503f8fb3762223ebdb69da085ac1e43e15996e458f3613d0f11d8c387b2eaeb4302aeeb00d291612bb0c00",
        ),
        (
            "fc51cd8e6218a1a38da47ed00230f0580816ed13ba3303ac5deb911548908025",
            "af82",
            "6291d657deec24024827e69c3abe01a30ce548a284743a445e3680d7db5ac3ac18ff9b538d16f290ae67f760984dc6594a7c15e9716ed28dc027beceea1ec40a",
        ),
    ] {
        let (key, msg, mut sig) = (hex(pk), hex(msg), hex(signature));
        assert!(verify(&key, &msg, &sig));
        assert!(!verify(&key, &msg[1..], &sig));
        assert!(!verify(&key[1..], &msg, &sig));
        for n in 0..64 {
            assert!(!verify(&key, &msg, &sig[..n]));
        }
        sig[0] ^= 1;
        assert!(!verify(&key, &msg, &sig));
        sig[0] ^= 1;
        sig.push(0);
        assert!(!verify(&key, &msg, &sig));
    }
}

#[test]
fn scalar_boundaries() {
    let mut order = scalar::L.map(u64::to_le_bytes);
    let bytes: &[u8; 32] = order.as_flattened().try_into().unwrap();
    assert_eq!(scalar(bytes), None);
    let mut full = [0; 64];
    full[..32].copy_from_slice(bytes);
    assert_eq!(reduce(full), [0; 4]);
    order[0][0] -= 1;
    let bytes: &[u8; 32] = order.as_flattened().try_into().unwrap();
    let largest = scalar(bytes).unwrap();
    full[..32].copy_from_slice(bytes);
    assert_eq!(reduce(full), largest);
    // Bring down a limb when the preceding remainder is L-1. The
    // quotient estimate must saturate before the multiply-subtract.
    full.copy_within(..32, 8);
    full[..8].fill(255);
    assert_eq!(reduce(full), largest);
}

fn reference(bytes: &[u8; 64]) -> scalar::Scalar {
    let mut x = [0u64; 4];
    for b in bytes.iter().rev() {
        for i in (0..8).rev() {
            let mut carry = u64::from((b >> i) & 1);
            for w in &mut x {
                let next = *w >> 63;
                *w = (*w << 1) | carry;
                carry = next;
            }
            if x.iter().rev().ge(scalar::L.iter().rev()) {
                let mut borrow = false;
                for (w, limb) in x.iter_mut().zip(scalar::L) {
                    (*w, borrow) = w.borrowing_sub(limb, borrow);
                }
            }
        }
    }
    x
}

fn recode<const W: usize>(n: scalar::Scalar) {
    let mut result = [0u64; 4];
    let mut gap = W;
    for digit in digits::<W>(n).into_iter().rev() {
        gap += 1;
        if digit != 0 {
            assert!(gap >= W && digit & 1 != 0 && digit.unsigned_abs() < (1 << (W - 1)));
            gap = 0;
        }
        let mut acc = i128::from(digit);
        for v in &mut result {
            acc += 2 * i128::from(*v);
            *v = acc as u64;
            acc >>= 64;
        }
        assert_eq!(acc, 0);
    }
    assert_eq!(result, n);
}

#[test]
fn reduction_and_recoding() {
    let mut input = [255; 64];
    for _ in 0..512 {
        let n = reduce(input);
        assert_eq!(n, reference(&input));
        recode::<5>(n);
        recode::<8>(n);
        input = deadlib_hash::sha512(&input);
    }
}
