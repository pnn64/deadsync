use super::*;

// Frozen using rand 0.10.5 StdRng, which shares the thread RNG's core.
#[test]
fn zero_key_vectors_and_reseed_boundary() {
    LOCAL.with_borrow_mut(|s| s.seed([0; 32]));
    assert_eq!(random_u64(), 0x53f95507_6a9af49b);
    assert_eq!(random_u16(), 0x1f81);
    assert_eq!(random_u32(), 0xd583265f);
    for _ in 4..15 {
        let _ = random_u32();
    }
    assert_eq!(random_u64(), 0x4188d50b_be261341);
    for _ in 17..63 {
        let _ = random_u32();
    }
    assert_eq!(random_u64(), 0xdf2cb7f4_df2572cb);
    for _ in 65..16383 {
        let _ = random_u32();
    }
    LOCAL.with_borrow(|s| assert_eq!((s.block, s.next), (1024, 63)));
    assert_eq!(random_u64() as u32, 0x231499f6);
    LOCAL.with_borrow(|s| {
        assert_eq!((s.block, s.next), (4, 1));
        assert_ne!(s.key, [0; 8]);
    });
}

#[test]
fn pack_order_and_token_encoding_share_one_stream() {
    LOCAL.with_borrow_mut(|s| s.seed(std::array::from_fn(|i| i as u8)));
    shuffle::<u32>(&mut []);
    shuffle(&mut [0]);
    let mut order: [usize; 24] = std::array::from_fn(|i| i);
    shuffle(&mut order);
    assert_eq!(
        order,
        [
            17, 2, 4, 1, 3, 5, 21, 18, 23, 13, 16, 11, 22, 9, 14, 7, 10, 6, 12, 20, 15, 19, 8, 0
        ]
    );
    assert_eq!(random_u32(), 0xaa40e9d7);
    assert_eq!(hex_lower(), "4913601fc2be46bce9c3cac3d91a1a36");
    assert_eq!(hex_upper(), "5940B308C2857C9F29D6E2548528D49A");
}

#[test]
fn portable_and_selected_backends_match() {
    let key = std::array::from_fn(|i| 0x23456789u32.wrapping_mul(i as u32));
    for n in (0..BLOCKS_PER_KEY).step_by(4) {
        let mut a = [0; 64];
        let mut b = [0; 64];
        chacha::portable(&key, n, &mut a);
        chacha::generate(&key, n, &mut b);
        assert_eq!(a, b);
        #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
        if std::is_x86_feature_detected!("sse2") {
            // SAFETY: SSE2 support was detected above.
            unsafe {
                chacha::sse2(&key, n, &mut b);
            }
            assert_eq!(a, b);
        }
    }
}
