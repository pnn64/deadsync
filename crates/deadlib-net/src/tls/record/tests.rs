use super::*;

// NIST GCM-AES128 example 2, pages 2–3.
// https://csrc.nist.gov/CSRC/media/Projects/Cryptographic-Standards-and-Guidelines/documents/examples/AES_GCM.pdf
#[test]
fn aes128_nist_example() {
    let key = aes::Key::new(&0xfeffe9928665731c6d6a8f9467308308u128.to_be_bytes()).unwrap();
    let j0 = 0xcafebabefacedbaddecaf88800000001u128.to_be_bytes();
    let plain = [
        0xd9313225f88406e5a55909c5aff5269a,
        0x86a7a9531534f7da2e4c303d8a318a72,
        0x1c3c0c95956809532fcf0e2449a6b525,
        0xb16aedf5aa0de657ba637b391aafd255,
    ]
    .map(u128::to_be_bytes);
    let expected = [
        0x42831ec2217774244b7221b784d0d49c,
        0xe3aa212f2c02a4e035c17e2329aca12e,
        0x21d514b25466931c7d8f6a5aac84aa05,
        0x1ba30b396a0aac973d58e091473f5985,
    ]
    .map(u128::to_be_bytes);
    let mut body = [0; 64];
    let tag = key.seal(j0, [0; 16], 0, plain.as_flattened(), &mut body);
    assert_eq!(body, expected.as_flattened());
    assert_eq!(u128::from_be_bytes(tag), 0x4d5c2af327cd64a62cf35abd2ba6fab4);
    assert!(key.open(j0, [0; 16], 0, &mut body, &tag));
    assert_eq!(body, plain.as_flattened());
}

#[test]
fn only_tls_key_sizes_are_accepted() {
    assert!(aes::Key::new(&[0; 24]).is_none());
    assert!(aes::Key::new(&[]).is_none());
    assert!(ChaCha::new(&[0; 16]).is_none());
    assert!(ChaCha::new(&[0; 33]).is_none());
}

#[test]
fn every_length_and_sequence_limit() {
    check_lengths::<Aes<16>>(&[0x1f; 16]);
    check_lengths::<Aes<32>>(&[0x1f; 32]);
}

#[test]
fn chacha_lengths_and_sequence_limit() {
    check_lengths::<ChaCha>(&[0x1f; 32]);
}
fn check_lengths<C: Cipher>(key: &[u8]) {
    let mut buffer = Buffer::new();
    let data: [u8; LIMIT] = core::array::from_fn(|i| (i ^ (i >> 8)) as u8);
    for v in [Version::Tls12, Version::Tls13] {
        let start = C::MAX_RECORDS - LIMIT as u64 - 1;

        let iv = [0xda; 12];
        let mut tx = Sender::<C>::new(v, key, iv, start).unwrap();
        let mut rx = Receiver::<C>::new(v, key, iv, start).unwrap();
        for n in 0..=LIMIT {
            let frame = tx.seal(23, &data[..n], buffer.wire::<C>(v)).unwrap();
            assert_eq!(rx.open(frame), Ok((23, &data[..n])));
        }
        assert_eq!(
            tx.seal(23, &[], buffer.wire::<C>(v)),
            Err(Error::KeyExhausted)
        );
        assert_eq!(rx.open(buffer.wire::<C>(v)), Err(Error::KeyExhausted));
    }
}

#[test]
fn tls13_authenticated_padding() {
    let v = Version::Tls13;
    for (inner, expected) in [
        (&[0, 0, 23, 0, 0, 0][..], Ok((23, &[0, 0][..]))),
        (&[0; 4], Err(Error::InvalidInner)),
        (&[20, 0], Err(Error::ProtectedCcs)),
        (&[], Err(Error::InvalidInner)),
    ] {
        let mut buf = Buffer::new();
        let size = 16 + inner.len();
        let wire = &mut buf.wire::<Aes<32>>(v)[..5 + size];
        let header = [23, 3, 3, 0, size as u8];
        wire[..5].copy_from_slice(&header);
        let mut rx = Receiver::<Aes<32>>::new(v, &[1; 32], [2; 12], 0).unwrap();
        let (aad, n) = rx.0.aad(&header, inner.len());
        let (data, tag) = wire[5..].split_at_mut(inner.len());
        tag.copy_from_slice(&rx.0.key.seal(rx.0.nonce(), aad, n, inner, data));
        assert_eq!(rx.open(wire), expected);
    }
}

#[test]
fn rejects_oversized_and_modified_headers() {
    for v in [Version::Tls12, Version::Tls13] {
        let key = [0x21; 32];
        let iv = [0x47; 12];
        let receiver = || Receiver::<Aes<32>>::new(v, &key, iv, 0).unwrap();
        let mut too_big = [0; 65540];
        too_big[..5].copy_from_slice(&[23, 3, 3, 255, 255]);
        assert_eq!(receiver().open(&mut too_big), Err(Error::TooLong));
        let mut buf = Buffer::new();
        let wire = Sender::<Aes<32>>::new(v, &key, iv, 0)
            .unwrap()
            .seal(23, b"abc", buf.wire::<Aes<32>>(v))
            .unwrap();
        for i in 0..5 {
            let mut bad = wire.to_vec();
            bad[i] ^= 1;
            assert!(receiver().open(&mut bad).is_err());
        }
    }
}

// https://www.rfc-editor.org/rfc/rfc8439#section-2.8.2
#[test]
fn chacha_aead_known_answer() {
    let key = ChaCha::new(&core::array::from_fn::<_, 32, _>(|i| 0x80 + i as u8)).unwrap();
    let nonce = 0x07000000404142434445464700000000u128.to_be_bytes();
    let aad = 0x50515253c0c1c2c3c4c5c6c700000000u128.to_be_bytes();
    let text=b"Ladies and Gentlemen of the class of '99: If I could offer you only one tip for the future, sunscreen would be it.";
    let mut body = [0; 114];
    let expected = [
        0xd31a8d34648e60db7b86afbc53ef7ec2,
        0xa4aded51296e08fea9e2b5a736ee62d6,
        0x3dbea45e8ca9671282fafb69da92728b,
        0x1a71de0a9e060b2905d6a5b67ecd3b36,
        0x92ddbd7f2d778b8c9803aee328091b58,
        0xfab324e4fad675945585808b4831d7bc,
        0x3ff4def08e4b7a9de576d26586cec64b,
    ]
    .map(u128::to_be_bytes);
    let tag = key.seal(nonce, aad, 12, text, &mut body);
    assert_eq!(&body[..112], expected.as_flattened());
    assert_eq!(&body[112..], &[0x61, 0x16]);
    assert_eq!(u128::from_be_bytes(tag), 0x1ae10b594f09e26a7e902ecbd0600691);
    assert!(key.open(nonce, aad, 12, &mut body, &tag));
    assert_eq!(body, text.as_slice());
}

#[test]
fn authenticate_before_rejecting_excess_plaintext() {
    fn check<C: Cipher>(key: &[u8]) {
        for version in [Version::Tls12, Version::Tls13] {
            let explicit = if version == Version::Tls12 && C::EXPLICIT_NONCE {
                8
            } else {
                0
            };
            let receiver = || Receiver::<C>::new(version, key, [0; 12], 0).unwrap();
            let size = MAX_PAYLOAD - 1;
            let header = [23, 3, 3, (size >> 8) as u8, size as u8];
            let mut wire = vec![0; 5 + size];
            wire[..5].copy_from_slice(&header);
            let mut rx = receiver();
            let payload = vec![23; size - explicit - 16];
            let (aad, n) = rx.0.aad(&header, payload.len());
            let (data, tag) = wire[5 + explicit..].split_at_mut(payload.len());
            tag.copy_from_slice(&rx.0.key.seal(rx.0.nonce(), aad, n, &payload, data));
            let mut damaged = wire.clone();
            *damaged.last_mut().unwrap() ^= 1;
            assert_eq!(receiver().open(&mut damaged), Err(Error::BadTag));
            assert_eq!(rx.open(&mut wire), Err(Error::TooLong));
            assert_eq!(rx.open(&mut wire), Err(Error::KeyExhausted));
        }
    }
    check::<Aes<16>>(&[3; 16]);
    check::<Aes<32>>(&[3; 32]);
    check::<ChaCha>(&[3; 32]);
}
