use super::*;
use field::F;

fn hex<const N: usize>(s: &str) -> [u8; N] {
    assert_eq!(s.len(), 2 * N);
    core::array::from_fn(|i| u8::from_str_radix(&s[i * 2..i * 2 + 2], 16).unwrap())
}
fn seeded(k: [u8; BYTES]) -> Exchange {
    let mut once = Some(k);
    Exchange::generate(|out| {
        *out = once.take().unwrap();
        Ok(())
    })
    .unwrap()
}
const ORDER: &str = "ffffffffffffffffffffffffffffffffffffffffffffffffc7634d81f4372ddf581a0db248b0a77aecec196accc52973";
const PRIME: &str = "fffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffeffffffff0000000000000000ffffffff";
const GENERATOR: &str = concat!(
    "04",
    "aa87ca22be8b05378eb1c71ef320ad746e1d3b628ba79b9859f741e082542a385502f25dbf55296c3a545e3872760ab7",
    "3617de4a96262c6f5d9e98bf9292dc29f8f41dbd289a147ce9da3113b5f0b8c00a60b1ce1d7e819d7a431d7c90ea0e5f"
);

#[test]
fn rfc5903_section_8_2() {
    let a = seeded(hex(
        "099F3C7034D4A2C699884D73A375A67F7624EF7C6B3C0F160647B67414DCE655E35B538041E649EE3FAEF896783AB194",
    ));
    let b = seeded(hex(
        "41CB0779B4BDB85D47846725FBEC3C9430FAB46CC8DC5060855CC9BDA0AA2942E0308312916B8ED2960E4BD55A7448FC",
    ));
    let ap = hex::<PUBLIC>(concat!(
        "04",
        "667842D7D180AC2CDE6F74F37551F55755C7645C20EF73E31634FE72B4C55EE6DE3AC808ACB4BDB4C88732AEE95F41AA",
        "9482ED1FC0EEB9CAFC4984625CCFC23F65032149E0E144ADA024181535A0F38EEB9FCFF3C2C947DAE69B4C634573A81C"
    ));
    let bp = hex::<PUBLIC>(concat!(
        "04",
        "E558DBEF53EECDE3D3FCCFC1AEA08A89A987475D12FD950D83CFA41732BC509D0D1AC43A0336DEF96FDA41D0774A3571",
        "DCFBEC7AACF3196472169E838430367F66EEBE3C6E70C416DD5F0C68759DD1FFF83FA40142209DFF5EAAD96DB9E6386C"
    ));
    let shared = hex::<BYTES>(
        "11187331C279962D93D604243FD592CB9D0A926F422E47187521287E7156C5C4D603135569B9E9D09CF5D4A270F59746",
    );
    assert_eq!(a.public(), &ap);
    assert_eq!(b.public(), &bp);
    assert_eq!(a.complete(&bp).unwrap().bytes(), &shared);
    assert_eq!(b.complete(&ap).unwrap().bytes(), &shared);
}

#[test]
fn rejects_biased_seeds_and_propagates_errors() {
    let mut one = [0; BYTES];
    one[BYTES - 1] = 1;
    let mut samples = [[0; BYTES], hex(ORDER), [255; BYTES], one].into_iter();
    let k = Exchange::generate(|out| {
        *out = samples.next().unwrap();
        Ok(())
    })
    .unwrap();
    assert_eq!(*k.public(), hex::<PUBLIC>(GENERATOR));
    assert!(samples.next().is_none());
    assert!(
        Exchange::generate(|out| {
            out[0] = 1;
            Err(std::io::ErrorKind::Other.into())
        })
        .is_err()
    );
}
#[test]
fn window_boundaries_and_full_width_x() {
    // Independent affine double-and-add results. For 6 and 38 the
    // recoded n-k triggers equal final summands in the 4- and 5-bit paths.
    let g = hex::<PUBLIC>(GENERATOR);
    for (k, x) in [
        (
            "000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000001",
            "aa87ca22be8b05378eb1c71ef320ad746e1d3b628ba79b9859f741e082542a385502f25dbf55296c3a545e3872760ab7",
        ),
        (
            "000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000002",
            "08d999057ba3d2d969260045c55b97f089025959a6f434d651d207d19fb96e9e4fe0e86ebe0e64f85b96a9c75295df61",
        ),
        (
            "000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000006",
            "627be1acd064d2b2226fe0d26f2d15d3c33ebcbb7f0f5da51cbd41f26257383021317d7202ff30e50937f0854e35c5df",
        ),
        (
            "000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000026",
            "081dd3666a57be69b8d22bf15ec27b014b32060b20f018c3f0467a5eb8c359725c7bb4e179bb42b5acf9732879a8bc72",
        ),
        (
            "100000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000",
            "13beee45e7f5d8f7f5a82b3740aa05fe35d95b85b24cadd3c59869221e1c78293abf3c5023f83b51712ae60efdb89d39",
        ),
        (
            "7fffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffff",
            "d13f9bd0c05b56cc30f60106a4b8e500693b9df05969cf47494d5d2c16854ef1d8692b3e09b80947f7357107616ddcb3",
        ),
        (
            "ffffffffffffffffffffffffffffffffffffffffffffffffc7634d81f4372ddf581a0db248b0a77aecec196accc52972",
            "aa87ca22be8b05378eb1c71ef320ad746e1d3b628ba79b9859f741e082542a385502f25dbf55296c3a545e3872760ab7",
        ),
        (
            "0000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000c5",
            "004d104b26ee5671f72c10c986841d3e65d285e2516161b7baa341b12631b9e32b6f0d5896d8431c51d5d93a37cbc90e",
        ),
    ] {
        let key = seeded(hex(k));
        let expected = hex::<BYTES>(x);
        assert_eq!(&key.public()[1..=BYTES], &expected);
        assert_eq!(key.complete(&g).unwrap().bytes(), &expected);
    }
}

#[test]
fn finite_canonical_coordinates_only() {
    let mut one = [0; BYTES];
    one[BYTES - 1] = 1;
    let mut g = hex::<PUBLIC>(GENERATOR);
    for tag in [0, 2, 3, 6, 7, 255] {
        g[0] = tag;
        assert!(seeded(one).complete(&g).is_err());
        assert!(seeded(one).complete(&g[..=BYTES]).is_err());
    }
    g[0] = 4;
    g[1] ^= 1;
    assert!(seeded(one).complete(&g).is_err());
    g[1..=BYTES].fill(0);
    g[1+BYTES..].copy_from_slice(&hex::<BYTES>("c306610fb0ae5a159cf45c06069f22a6c5eb3641c602d42dea2c4b4f75550793406d80d2b91ad54f9048bd487af1ade1"));
    assert_eq!(*seeded(one).complete(&g).unwrap().bytes(), [0; BYTES]);
    g[1..=BYTES].copy_from_slice(&hex::<BYTES>(PRIME));
    assert!(seeded(one).complete(&g).is_err());
    g = hex::<PUBLIC>(GENERATOR);
    g[1 + BYTES..].copy_from_slice(&hex::<BYTES>(PRIME));
    assert!(seeded(one).complete(&g).is_err());
}

#[test]
fn field_products_match_bitwise_reference() {
    type Field = F<false>;
    let mut state = 1u64;
    let mut values = [[0; LIMBS]; 20];
    values[1] = Field::ONE.0;
    values[2] = field::words(&hex(PRIME));
    values[2][0] -= 1;
    values[3] = [
        u64::MAX,
        u64::MAX,
        u64::MAX,
        u64::MAX,
        u64::MAX,
        u64::MAX - 1,
    ];
    for v in values[4..].iter_mut().flatten() {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        *v = state;
    }
    for a in values.map(F::<false>) {
        assert_eq!(a.half().twice().0, a.0);
        if a.0 != [0; LIMBS] {
            assert_eq!(a.mul(a.inverse()).0, Field::ONE.0);
        }
        for b in values.map(F::<false>) {
            let mut r = Field::ZERO;
            for byte in b.encode() {
                for bit in (0..8).rev() {
                    r = r.twice();
                    if byte & (1 << bit) != 0 {
                        r = r.add(a);
                    }
                }
            }
            assert_eq!(r.0, a.mul(b).0);
        }
    }
}

#[test]
fn accelerated_field_matches_portable() {
    if !accelerated() {
        return;
    }
    let mut state = 0x5169a05550172f1bu64;
    let mut next = || {
        let words = core::array::from_fn(|_| {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            state
        });
        F::<false>(words)
    };
    let mut max = field::words(&hex(PRIME));
    max[0] -= 1;
    let edges = [
        F::<false>::ZERO,
        F::ONE,
        F(max),
        F([u64::MAX, u64::MAX, u64::MAX, 0, 0, 0]),
        F([0xffff_ffff; 6]),
        F([0xffff_ffff_0000_0000; 6]),
    ];
    let check = |x: F<false>, y: F<false>| {
        let (a, b) = (F::<true>(x.0), F::<true>(y.0));
        assert_eq!(a.add(b).0, x.add(y).0);
        assert_eq!(a.square().0, x.square().0);
        assert_eq!(a.mul(b).0, x.mul(y).0);
    };
    for x in edges {
        for y in edges {
            check(x, y);
        }
    }
    for _ in 0..8192 {
        check(next(), next());
    }
}
