use core::hash::{BuildHasher, Hash, Hasher};
use deadlib_hash::{FxBuildHasher, FxHasher};

#[test]
fn integer_vectors_from_rustc_hash_2_1_3() {
    let b = FxBuildHasher;
    let b32 = usize::BITS == 32;
    assert_eq!(b.hash_one(0_u64), 0);
    assert_eq!(
        b.hash_one(1_u8),
        if b32 {
            3001993707
        } else {
            12157901119326311915
        }
    );
    assert_eq!(
        b.hash_one(u32::MAX),
        if b32 { 1293006356 } else { 7729994835221066939 }
    );
    assert_eq!(
        b.hash_one(u64::MAX),
        if b32 { 1017982517 } else { 6288842954450348564 }
    );
    assert_eq!(
        b.hash_one(u128::MAX),
        if b32 {
            2156022013
        } else {
            11702830760530184999
        }
    );
    assert_eq!(
        b.hash_one(i8::MIN),
        if b32 { 2000713177 } else { 6684841074112525780 }
    );
    assert_eq!(
        b.hash_one(i32::MIN),
        if b32 { 16384 } else { 9943947977240134995 }
    );
    assert_eq!(b.hash_one(i128::MIN), if b32 { 16384 } else { 33554432 });
    assert_eq!(
        b.hash_one(usize::MAX),
        if b32 { 1293006356 } else { 6288842954450348564 }
    );
}

#[test]
fn byte_vectors_from_rustc_hash_2_1_3() {
    // These are raw writes, not the length/sentinel-encoded Hash for a slice or str.
    let vectors: &[(&[u8], u64, u64)] = &[
        (b"", 2673204745, 17606491139363777937),
        (b"\0", 2948228584, 5448590020104574886),
        (b"\0\0\0\0\0\0", 3223252423, 16766921560080789783),
        (b"\x01", 2943445104, 5922447956811044110),
        (b"\x02", 1055423297, 5229781508510959783),
        (b"uwu", 2699662140, 7168164714682931527),
        (
            b"These are some bytes for testing rustc_hash.",
            2303640537,
            2349210501944688211,
        ),
    ];
    for &(bytes, expected32, expected64) in vectors {
        let mut h = FxHasher::default();
        h.write(bytes);
        assert_eq!(
            h.finish(),
            if usize::BITS == 32 {
                expected32
            } else {
                expected64
            }
        );
    }
}

#[test]
fn byte_streams_match_upstream_across_chunk_boundaries() {
    // Reference aggregate generated on 64-bit and 32-bit Windows using
    // rustc-hash 2.1.3. Includes distinct seeds, unaligned slices, every
    // length through 511, and multiple writes on the same hasher.
    let bytes: [u8; 527] =
        core::array::from_fn(|i| (i.wrapping_mul(113).wrapping_add(37) ^ (i >> 3)) as u8);
    let mut result = 0_u64;
    for seed in [0, 42, usize::MAX] {
        for offset in 0..16 {
            for len in 0..=511 {
                let mut h = FxHasher::with_seed(seed);
                h.write(&bytes[offset..offset + len]);
                result = result.rotate_left(11).wrapping_add(h.finish());
                let split = len / 3;
                h.write(&bytes[offset..offset + split]);
                h.write(&bytes[offset + split..offset + len]);
                result = result.rotate_left(11).wrapping_add(h.finish());
            }
        }
    }
    let expected = if usize::BITS == 32 {
        0xfab6_320f_06c1_b7c0
    } else {
        0x003f_4cb6_1759_e74d
    };
    assert_eq!(result, expected);
}

#[test]
fn float_batches_preserve_every_bit_and_write_boundary() {
    let mut state = 0x1a2b_3c4d_u32;
    let mut values: [f32; 265] = core::array::from_fn(|_| {
        state ^= state << 13;
        state ^= state >> 17;
        state ^= state << 5;
        f32::from_bits(state)
    });
    for (out, bits) in values.iter_mut().zip([
        0,
        0x8000_0000,
        0x7f80_0000,
        0xff80_0000,
        0x7f80_0001,
        0x7fc0_0001,
        0xffc0_0100,
        1,
        u32::MAX,
    ]) {
        *out = f32::from_bits(bits);
    }
    for seed in [0, 7, usize::MAX] {
        for offset in 0..8 {
            for len in 0..=256 {
                let xs = &values[offset..offset + len];
                let mut scalar = FxHasher::with_seed(seed);
                "prefix".hash(&mut scalar);
                let mut batched = scalar.clone();
                for &v in xs {
                    scalar.write_u32(v.to_bits());
                }
                for chunk in xs.chunks(13) {
                    batched.write_f32_bits(chunk);
                }
                batched.write_f32_bits(&[]);
                assert_eq!(
                    batched.finish(),
                    scalar.finish(),
                    "offset={offset} len={len}"
                );
                scalar.write_u64(0xff98_7654_3210_1234);
                batched.write_u64(0xff98_7654_3210_1234);
                assert_eq!(batched.finish(), scalar.finish());
            }
        }
    }
}

#[cfg(feature = "std")]
#[test]
fn standard_map_and_set_support_borrowed_keys_and_reuse() {
    use deadlib_hash::{FxHashMap, FxHashSet};

    let mut map = FxHashMap::with_capacity_and_hasher(32, FxBuildHasher);
    let mut set = FxHashSet::with_capacity_and_hasher(32, FxBuildHasher);
    for i in 0..256 {
        let k = format!("texture/{i}");
        map.insert(k.clone(), i);
        set.insert(k);
    }
    for i in (0..256).rev() {
        let k = format!("texture/{i}");
        assert_eq!(map.remove(k.as_str()), Some(i));
        assert!(set.remove(k.as_str()));
    }
    assert!(map.is_empty() && set.is_empty());
}

#[cfg(feature = "std")]
#[test]
fn randomized_builder_respects_borrowed_keys_and_clone() {
    use deadlib_hash::RandomFxBuildHasher;
    use std::hash::BuildHasher;

    let a = RandomFxBuildHasher::default();
    let copy = a.clone();
    let b = RandomFxBuildHasher::default();
    let mut different = false;
    for n in 0..4096 {
        let owned = format!("Some/Pack/File-{n:04x}.png");
        let view = owned.as_str();
        assert_eq!(a.hash_one(&owned), a.hash_one(view));
        assert_eq!(a.hash_one((&owned, n)), a.hash_one((view, n)));
        assert_eq!(a.hash_one(view), copy.hash_one(view));
        different |= a.hash_one(view) != b.hash_one(view);
    }
    assert!(
        different,
        "distinct table seeds should not repeat the same hashes"
    );
}
