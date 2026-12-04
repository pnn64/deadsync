use core::hash::{Hash, Hasher};
use deadlib_hash::{Xxh64, xxh64};

#[test]
fn known_digests() {
    assert_eq!(xxh64(0, b""), 0xef46_db37_51d8_e999);
    assert_eq!(xxh64(0, b"a"), 0xd24e_c4f1_a98c_6e5b);
    assert_eq!(xxh64(0, b"abc"), 0x44bc_2cf5_ad77_0999);

    // Both sides of the first stripe boundary, from twox-hash 2.1.5.
    let bytes = core::array::from_fn::<_, 32, _>(|i| (i * 113 + 37) as u8);
    let seed = 0xc0_01_53_42_0a;
    assert_eq!(xxh64(seed, &bytes[..31]), 0x3b62_e69f_e117_971e);
    assert_eq!(xxh64(seed, &bytes), 0xdf5b_f5d6_55ae_d417);
}

#[test]
fn noteskin_fingerprints_and_stream_splits_match_the_reference() {
    let bytes = core::array::from_fn::<_, 256, _>(|i| (i * 113 + 37) as u8);
    let mut total = Xxh64::default();
    for len in 0..=bytes.len() {
        let input = &bytes[..len];
        let expected = xxh64(0, input);
        for boundary in 0..=len {
            let mut split = Xxh64::default();
            split.write(&input[..boundary]);
            assert_eq!(split.finish(), xxh64(0, &input[..boundary]));
            split.write(&[]);
            split.write(&input[boundary..]);
            assert_eq!(split.finish(), expected, "len {len}, split {boundary}");
        }
        total.write(&expected.to_le_bytes());
    }
    // The existing noteskin test generated this reference with twox-hash 2.1.5.
    assert_eq!(total.finish(), 0x957e_9b34_dad5_263a);
}

#[test]
fn integer_and_string_hashing_preserves_the_hasher_byte_stream() {
    let text = "C:/Songs/Pack/段位.crs";
    let number = 0xffc7_24b1_773a_0055_u64;
    let seed = 0xc0_01_53_42_0a;
    for padding in 0..64 {
        let prefix = vec![b'x'; padding];
        let mut bytes = prefix.clone();
        bytes.extend_from_slice(text.as_bytes());
        bytes.push(255);
        bytes.extend_from_slice(&number.to_ne_bytes());
        bytes.extend_from_slice(&(-301_i32).to_ne_bytes());
        bytes.extend_from_slice(&usize::MAX.to_ne_bytes());

        let mut hash = Xxh64::with_seed(seed);
        hash.write(&prefix);
        text.hash(&mut hash);
        hash.write_u64(number);
        hash.write_i32(-301);
        hash.write_usize(usize::MAX);
        assert_eq!(hash.finish(), xxh64(seed, &bytes));
    }
}
