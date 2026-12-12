pub(super) fn nick() -> String {
    format!("NICK justinfan{}\r\n", random_u32())
}

pub(super) fn temporary_name(prefix: &str) -> String {
    use std::fmt::Write as _;
    let mut name = String::with_capacity(prefix.len() + 16);
    name.push_str(prefix);
    write!(name, "{:016x}", random_u64()).unwrap();
    name
}

// Appended to the isolated copy so no seed or key access exists in the public API.
pub(super) fn check() {
    use rand::{Rng, RngExt, SeedableRng, rngs::StdRng, seq::SliceRandom};
    use std::fmt::Write;

    fn reset(seed: [u8; 32]) -> StdRng {
        LOCAL.with_borrow_mut(|s| s.seed(seed));
        StdRng::from_seed(seed)
    }
    for i in 0..16u8 {
        let seed = std::array::from_fn(|j| i.wrapping_mul(17).wrapping_add(j as u8));
        let mut old = reset(seed);
        let key = LOCAL.with_borrow(|s| s.key);
        for block in (0..1024).step_by(4) {
            let mut portable = [0; 64];
            chacha::portable(&key, block, &mut portable);
            for word in portable {
                assert_eq!(word, old.next_u32());
                assert_eq!(word, random_u32());
            }
        }
        LOCAL.with_borrow(|s| assert_eq!((s.block, s.next), (1024, 64)));
        let first = random_u32();
        let fresh = LOCAL.with_borrow(|s| {
            assert_eq!((s.block, s.next), (4, 1));
            assert_ne!(s.key, key);
            let mut bytes = [0; 32];
            for (dst, word) in bytes.chunks_exact_mut(4).zip(s.key) {
                dst.copy_from_slice(&word.to_le_bytes());
            }
            bytes
        });
        assert_eq!(first, StdRng::from_seed(fresh).next_u32());

        for skip in 0..64 {
            let mut old = reset(seed);
            for _ in 0..skip {
                assert_eq!(old.next_u32(), random_u32());
            }
            assert_eq!(old.random::<u64>(), random_u64());
            assert_eq!(old.random::<u16>(), random_u16());
            let mut bytes = [0; 16];
            old.fill(&mut bytes);
            let mut expected = String::new();
            for b in bytes {
                write!(expected, "{b:02x}").unwrap();
            }
            assert_eq!(expected, hex_lower());
            old.fill_bytes(&mut bytes);
            expected.clear();
            for b in bytes {
                write!(expected, "{b:02X}").unwrap();
            }
            assert_eq!(expected, hex_upper());
            assert_eq!(old.next_u32(), random_u32());
        }
        let mut old = reset(seed);
        assert_eq!(nick(), format!("NICK justinfan{}\r\n", old.next_u32()));
        for prefix in [".workshop-", ".workshop-backup-"] {
            assert_eq!(
                temporary_name(prefix),
                format!("{prefix}{:016x}", old.next_u64())
            );
        }
        for len in (0..=512).chain([
            1023, 1024, 1025, 1625, 1626, 1627, 2048, 4096, 8192, 16384, 65534, 65535, 65536,
            65537, 100000,
        ]) {
            let mut old = reset(seed);
            if len > 16384 {
                // For the single-factor tail, compare one uninterrupted key
                // with StdRng. Start both beyond the normal reseed point.
                // The live reseed is exercised separately above.
                LOCAL.with_borrow_mut(|s| s.block = 1028);
                for _ in 0..1028 * 16 {
                    let _ = old.next_u32();
                }
            }
            let mut a: Vec<_> = (0..len).collect();
            let mut b = a.clone();
            a.shuffle(&mut old);
            shuffle(&mut b);
            assert!(a == b, "permutation {i}/{len}");
            assert_eq!(old.next_u32(), random_u32(), "next word {i}/{len}");
        }
    }
    println!("16 full keys and reseeds, 1024 mixed streams, 8448 shuffles passed");
}
