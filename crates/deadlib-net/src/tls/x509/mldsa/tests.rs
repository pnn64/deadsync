use super::*;

// Locally generated OpenSSL 3.5.6 SPKI followed by a pure ML-DSA
// signature over the indicated ASCII message. No private keys retained.
#[test]
fn external_signatures() {
    for (id, n, bytes, msg) in [
        (
            0x0904,
            1312,
            include_bytes!("vector44.bin").as_slice(),
            b"DeadSync ML-DSA-44",
        ),
        (
            0x0905,
            1952,
            include_bytes!("vector65.bin").as_slice(),
            b"DeadSync ML-DSA-65",
        ),
        (
            0x0906,
            2592,
            include_bytes!("vector87.bin").as_slice(),
            b"DeadSync ML-DSA-87",
        ),
    ] {
        let (spki, sig) = bytes.split_at(n + 22);
        let pk = PublicKey(Reader(spki).only(48).unwrap());
        pk.mldsa(id, msg, sig).unwrap();
        assert!(pk.mldsa(id, b"", sig).is_err());
        assert!(pk.mldsa(id, msg, &sig[..sig.len() - 1]).is_err());
        assert!(pk.mldsa(id ^ 1, msg, sig).is_err());
        let raw = &spki[22..];
        let portable = match id {
            0x0904 => check::<4, 4, 32, 39, 78, 80, false>(raw, msg, sig),
            0x0905 => check::<6, 5, 48, 49, 196, 55, false>(raw, msg, sig),
            _ => check::<8, 7, 64, 60, 120, 75, false>(raw, msg, sig),
        };
        assert!(portable);
    }
}

#[test]
fn hint_encoding() {
    assert_eq!(
        hints::<2>(&[0, 255, 1, 0, 2, 3]).unwrap(),
        [&[0, 255][..], &[1][..]]
    );
    for bad in [
        &[0, 0, 2, 2][..],
        &[2, 1, 2, 2],
        &[0, 1, 2, 1],
        &[0, 0, 3, 3],
        &[1, 0, 0, 0],
        &[0],
    ] {
        assert!(hints::<2>(bad).is_none());
    }
}

#[test]
fn high_bits_and_hints() {
    for m in [16, 44] {
        let step = (Q - 1) / m;
        for high in 0..=m {
            for low in [-step / 2, -step / 2 + 1, -1, 0, 1, step / 2, step / 2 + 1] {
                let r = (high * step + low).rem_euclid(Q);
                // Reference the centered residue, including q-1 wrap.
                let mut low = r % step;
                if low > step / 2 {
                    low -= step;
                }
                let mut hi = (r - low) / step;
                if hi == m {
                    hi = 0;
                    low -= 1;
                }
                let adjusted = (hi + if low > 0 { 1 } else { -1 }).rem_euclid(m);
                let mut p = [r; 256];
                let mut packed = [0; 192];
                if m == 44 {
                    commit::<true>(&mut p, &[1], &mut packed);
                } else {
                    commit::<false>(&mut p, &[1], &mut packed);
                }
                assert_eq!([p[0], p[1]], [hi, adjusted]);
            }
        }
    }
}

#[test]
fn response_norm() {
    for (bits, beta) in [(18, 78), (20, 196), (20, 120)] {
        let gamma = 1 << (bits - 1);
        for x in [0, gamma - beta - 1, gamma - beta, gamma - beta + 1] {
            for v in [x, -x] {
                let mut bytes = [0u8; 640];
                for i in 0..256 {
                    let value = if i == 255 { gamma - v } else { gamma };
                    for j in 0..bits {
                        let bit = i * bits + j;
                        bytes[bit / 8] |= (((value >> j) & 1) as u8) << (bit % 8);
                    }
                }
                let mut p = [0; 256];
                let valid = if bits == 18 {
                    response::<true>(&bytes[..576], beta, &mut p)
                } else {
                    response::<false>(&bytes, beta, &mut p)
                };
                assert_eq!(valid, x < gamma - beta);
                assert_eq!(p[255], v);
            }
        }
    }
}

#[test]
fn shake_prefix_and_boundaries() {
    let prefix = [7; 66];
    for n in [0, 1, 69, 70, 71, 135, 136, 137, 205, 206, 207, 4096] {
        let msg = vec![5; n];
        assert_eq!(
            Sponge::<136>::prefixed::<64>(&prefix, &msg),
            shake256::<64>(&[&prefix[..], &msg].concat())
        );
    }
}

#[cfg(target_arch = "x86_64")]
#[test]
fn batched_matrix_and_transform() {
    if !std::is_x86_feature_detected!("avx2") {
        return;
    }
    for seed in 0..12 {
        let rho = [seed; 32];
        let mut batch = [[0; 256]; 4];
        for i in (0..32).step_by(4) {
            // SAFETY: checked AVX2 above. Include batches across row boundaries.
            unsafe { x86::expand::<5>(&rho, i, &mut batch) };
            for (j, p) in batch.iter_mut().enumerate() {
                let mut expected = matrix(&rho, (i + j) / 5, (i + j) % 5);
                assert_eq!(*p, expected);
                ntt(&mut expected);
                transform::<true>(p);
                assert_eq!(*p, expected);
                let c = expected;
                let sum = core::array::from_fn(|i| c[i] as i64 * 1_234_567);
                finish(&sum, &c, &mut expected);
                // SAFETY: checked AVX2 above.
                unsafe { x86::inverse(&sum, &c, p) };
                assert_eq!(*p, expected);
            }
        }
    }
}
