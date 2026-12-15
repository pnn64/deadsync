use deadlib_hash::{Sha256, sha256};

fn expected(hex: &str) -> [u8; 32] {
    assert_eq!(hex.len(), 64);
    core::array::from_fn(|i| u8::from_str_radix(&hex[2 * i..2 * i + 2], 16).unwrap())
}

#[test]
fn standard_sha256_vectors() {
    for (input, digest) in [
        (&b""[..], "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"),
        (&b"abc"[..], "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"),
        (&b"abcdbcdecdefdefgefghfghighijhijkijkljklmklmnlmnomnopnopq"[..], "248d6a61d20638b8e5c026930c3e6039a33ce45964ff2167f6ecedd419db06c1"),
        (&b"abcdefghbcdefghicdefghijdefghijkefghijklfghijklmghijklmnhijklmnoijklmnopjklmnopqklmnopqrlmnopqrsmnopqrstnopqrstu"[..], "cf5b16a778af8380036ce59e7b0492370b249b11e8f07a51afac45037afee9d1"),
    ] {
        assert_eq!(sha256(input),expected(digest));
        let mut stream=Sha256::new();
        for b in input { stream.update(core::slice::from_ref(b)); }
        assert_eq!(stream.finalize(),expected(digest));
    }
    let mut million = Sha256::new();
    let block = [b'a'; 1000];
    for _ in 0..1000 {
        million.update(&block);
    }
    assert_eq!(
        million.finalize(),
        expected("cdc76e5c9914fb9281a1c7e284d73e67f1809a48a497200e046d39ccc7112cd0")
    );
}

fn input() -> [u8; 4096] {
    let mut x = 0x0123_4567_89ab_cdef_u64;
    core::array::from_fn(|_| {
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        x as u8
    })
}

#[test]
fn padding_boundaries_and_all_two_part_splits() {
    // Independently generated with hashlib.sha256.
    let bytes = input();
    for (n, digest) in [
        (
            1,
            "27952171c7fcdf0ddc765ab4f4e1c537cb29e5e533d57b3456257ee785c81711",
        ),
        (
            16,
            "3fc53d0accbd12e372e52d78e7ab1468e310ed3d7a78832cb6dadf55d2b2ad91",
        ),
        (
            55,
            "3f27e4d2b739b263b52b3c648322cefcfc51e094a86e45d20721b4814577299a",
        ),
        (
            56,
            "34fe2aaf2e7ee19167cf4c0fa639a3e73b39e8427d779bb9eb29ce828c9453dc",
        ),
        (
            63,
            "5582f48a1f9809e6d7fc808a075aaf175dad6fbe6f4f8557efdd0b7e460c0183",
        ),
        (
            64,
            "7129524c3a74b0b2a5dad9cbc80c1ef69d63f146ee46731cf1903bc783b26119",
        ),
        (
            65,
            "9e5e454e2c0a3f37f130f4f07e06033ab92c65fa56cbea6c306ad710f99fa4b9",
        ),
        (
            127,
            "8d9c6e1aaa62132fe85311a6cb668a2fbe8316a092b3087daebcfa29406ba7af",
        ),
        (
            128,
            "1421cbb0c4d73854d98a4af88dc1e4f7b673c2610debab5d0d16268baa141e93",
        ),
        (
            129,
            "8c21f99cad1f8d63c06b3e9bac55e84998fd1019a53d0ece0bdb85c9a074a10a",
        ),
        (
            255,
            "2910860ca9675b016f1a8c4a6cff011f79ca1eac9e66b3a825216a53f3aaab36",
        ),
        (
            256,
            "6d303365f8f2b7753689239d92f429d2e33a61a1d9ce1680e8c1515c5aec8163",
        ),
        (
            1024,
            "3d6f8274f4529d69913b3dce4eb7b944cb2a2461c2b12525afbbbd5ba7679bcc",
        ),
    ] {
        let digest = expected(digest);
        assert_eq!(sha256(&bytes[..n]), digest);
        for split in 0..=n {
            let mut hasher = Sha256::new();
            hasher.update(&bytes[..split]);
            hasher.update(&[]);
            hasher.update(&bytes[split..n]);
            assert_eq!(hasher.finalize(), digest, "len {n} split {split}");
        }
    }
}

#[test]
fn aggregate_reference_for_all_lengths_and_streams() {
    let bytes = input();
    let mut aggregate = Sha256::new();
    for n in 0..=bytes.len() {
        let digest = sha256(&bytes[..n]);
        aggregate.update(&digest);
        // Walk a different split pattern for each length.
        let mut hash = Sha256::new();
        for chunk in bytes[..n].chunks(n % 127 + 1) {
            hash.update(chunk);
        }
        assert_eq!(hash.finalize(), digest);
    }
    assert_eq!(
        aggregate.finalize(),
        expected("5caa4809a37ddf070434c25d7faa112ff54fcf8f86f6c3661aa828f3e49e3a94")
    );
}

#[test]
fn cloned_streams_are_independent() {
    let bytes = input();
    for len in [0, 1, 55, 56, 63, 64, 65, 127, 128, 129, 1024] {
        let mut a = Sha256::default();
        a.update(&bytes[..len]);
        let mut b = a.clone();
        a.update(&bytes[len..len + 12]);
        b.update(&bytes[len..len + 130]);
        assert_eq!(a.finalize(), sha256(&bytes[..len + 12]));
        assert_eq!(b.finalize(), sha256(&bytes[..len + 130]));
    }
}
