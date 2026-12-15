use super::*;
use field::F;

fn hex<const N: usize>(s: &str) -> [u8; N] {
    assert_eq!(s.len(), 2 * N);
    core::array::from_fn(|i| u8::from_str_radix(&s[i * 2..i * 2 + 2], 16).unwrap())
}
fn seeded(k: [u8; 32]) -> Exchange {
    let mut once = Some(k);
    Exchange::generate(|out| {
        *out = once.take().unwrap();
        Ok(())
    })
    .unwrap()
}
fn generator() -> [u8; 65] {
    hex(concat!(
        "04",
        "6b17d1f2e12c4247f8bce6e563a440f277037d812deb33a0f4a13945d898c296",
        "4fe342e2fe1a7f9b8ee7eb4a7c0f9e162bce33576b315ececbb6406837bf51f5"
    ))
}

#[test]
fn rfc5903_section_8_1() {
    let a = hex("C88F01F510D9AC3F70A292DAA2316DE544E9AAB8AFE84049C62A9C57862D1433");
    let b = hex("C6EF9C5D78AE012A011164ACB397CE2088685D8F06BF9BE0B283AB46476BEE53");
    let ap = hex::<65>(concat!(
        "04",
        "DAD0B65394221CF9B051E1FECA5787D098DFE637FC90B9EF945D0C3772581180",
        "5271A0461CDB8252D61F1C456FA3E59AB1F45B33ACCF5F58389E0577B8990BB3"
    ));
    let bp = hex::<65>(concat!(
        "04",
        "D12DFB5289C8D4F81208B70270398C342296970A0BCCB74C736FC7554494BF63",
        "56FBF3CA366CC23E8157854C13C58D6AAC23F046ADA30F8353E74F33039872AB"
    ));
    let shared = hex::<32>("D6840F6B42F6EDAFD13116E0E12565202FEF8E9ECE7DCE03812464D04B9442DE");
    for (k, public, peer) in [(a, ap, bp), (b, bp, ap)] {
        let e = seeded(k);
        assert_eq!(*e.public(), public);
        assert_eq!(*e.complete(&peer).unwrap().bytes(), shared);
        assert_eq!(point::generate::<false>(&k).public(), public);
        assert_eq!(
            point::Point::<false>::parse(&peer)
                .unwrap()
                .times(&k)
                .shared(),
            shared
        );
    }
}

const ORDER: &str = "ffffffff00000000ffffffffffffffffbce6faada7179e84f3b9cac2fc632551";
const PRIME: &str = "ffffffff00000001000000000000000000000000ffffffffffffffffffffffff";
#[test]
fn rejects_biased_seeds_and_propagates_errors() {
    let mut one = [0; 32];
    one[31] = 1;
    let mut samples = [[0; 32], hex(ORDER), [255; 32], one].into_iter();
    let k = Exchange::generate(|out| {
        *out = samples.next().unwrap();
        Ok(())
    })
    .unwrap();
    assert_eq!(*k.public(), generator());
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
fn edge_scalars_and_equal_last_summands() {
    for (n, x) in [
        (
            1,
            "6b17d1f2e12c4247f8bce6e563a440f277037d812deb33a0f4a13945d898c296",
        ),
        (
            2,
            "7cf27b188d034f7e8a52380304b51ac3c08969e277f21b35a60b48fc47669978",
        ),
        (
            34,
            "2f9e6ebf717def118d1a092fce97133919cf2d31b7f8be6cfb7fdbe16820999e",
        ),
        (
            162,
            "a0a464655dfd6a889c8f9ab5bfbc820b357cecbde78e721aa37509e4a147ba65",
        ),
    ] {
        let mut low = [0; 32];
        low[31] = n;
        let mut high = hex::<32>(ORDER);
        let last = u16::from_be_bytes([high[30], high[31]]) - n as u16;
        high[30..].copy_from_slice(&last.to_be_bytes());
        let a = seeded(low);
        let b = seeded(high);
        let x = hex::<32>(x);
        assert_eq!(&a.public()[1..33], &x);
        assert_eq!(&b.public()[1..33], &x);
        assert_ne!(&a.public()[33..], &b.public()[33..]);
        assert_eq!(*a.complete(&generator()).unwrap().bytes(), x);
        assert_eq!(*b.complete(&generator()).unwrap().bytes(), x);
    }
}

#[test]
fn canonical_finite_points_only() {
    let mut one = [0; 32];
    one[31] = 1;
    let mut b = generator();
    for tag in [0, 2, 3, 6, 7, 255] {
        b[0] = tag;
        assert!(seeded(one).complete(&b).is_err());
        assert!(seeded(one).complete(&b[..33]).is_err());
    }
    b[0] = 4;
    b[1] ^= 1;
    assert!(seeded(one).complete(&b).is_err());
    b[1..33].fill(0);
    b[33..].copy_from_slice(&hex::<32>(
        "66485c780e2f83d72433bd5d84a06bb6541c2af31dae871728bf856a174f93f4",
    ));
    // The affine x coordinate can be zero. Unlike X25519 the finite
    // point is valid and its full-width shared x must be retained.
    assert_eq!(*seeded(one).complete(&b).unwrap().bytes(), [0; 32]);
    b[1..33].copy_from_slice(&hex::<32>(PRIME));
    assert!(seeded(one).complete(&b).is_err());
    b[33..].copy_from_slice(&hex::<32>(PRIME));
    assert!(seeded(one).complete(&b).is_err());
}
#[test]
fn arithmetic_matches_portable_carry_chains() {
    fn check<const FAST: bool>() {
        let mut state = 1u64;
        let mut values = [[0u64; 4]; 68];
        values[1] = [1, 0, 0, 0];
        values[2] = field::words(&hex(PRIME));
        values[2][0] -= 1;
        values[3] = [u64::MAX, u64::MAX, u64::MAX, 0xffffffff00000000];
        for v in values[4..].iter_mut().flatten() {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            *v = state;
        }
        for a in values.map(F::<FAST>) {
            assert_eq!(a.square().0, a.portable_mul(a).0);
            assert_eq!(a.half().twice().0, a.0);
            for b in values.map(F::<FAST>) {
                assert_eq!(a.add(b).0, a.portable_add(b).0);
                assert_eq!(a.sub(b).0, a.portable_sub(b).0);
                assert_eq!(a.mul(b).0, a.portable_mul(b).0);
            }
        }
    }
    check::<false>();
    if accelerated() {
        check::<true>();
    }
}
