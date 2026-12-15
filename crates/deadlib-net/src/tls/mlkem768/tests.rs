use super::*;

fn hex<const N: usize>(s: &str) -> [u8; N] {
    assert_eq!(s.len(), 2 * N);
    core::array::from_fn(|i| u8::from_str_radix(&s[i * 2..i * 2 + 2], 16).unwrap())
}

#[test]
fn sha3_and_shake() {
    assert_eq!(
        h(b"abc"),
        hex("3a985da74fe225b2045c172d6bd390bd855f086e3e9d525b46bfe24511431532")
    );
    assert_eq!(
        g(b"abc"),
        hex(concat!(
            "b751850b1a57168a5693cd924b6b096e08f621827444f70d884f5d0240d2712e",
            "10e116e9192af3c91a7ec57647e3934057340b4cf408d5a56592f8274eec53f0"
        ))
    );
    assert_eq!(
        &sponge::Sponge::shake128(b"abc").block()[..32],
        &hex::<32>("5881092dd818bf5cf8a3ddb793fbcba74097d5c526a6d35f97b83351940f2cc8")
    );
    assert_eq!(
        shake256::<32>(b"abc"),
        hex("483366601360a8771c6863080cc4114d8db44530f8f1e1ee4f94ea37e78b5739")
    );
}

#[test]
fn nist_keygen_and_implicit_rejection() {
    // NIST ACVP ML-KEM-keyGen-FIPS203 group 2, test 26. SHA3-256
    // fingerprints cover all bytes of the published expanded keys.
    let mut ek = [0; EK];
    let key = Key::generate(&mut ek, |seed| {
        *seed = hex(concat!(
            "662F991D44C84D2580DD89393968EC2DDD33B905195C3596EC5293CD714F78CB",
            "C843F5583D31B7593C28859DA3A127764D124352B6A7CC5B87D74FFC22894E05"
        ));
        Ok(())
    })
    .unwrap();
    assert_eq!(
        h(&ek),
        hex("fc9cb40f71a8c3d42287012fa224bba234ce4ca619b72a9a5641e610ebb871e5")
    );
    let mut dk = [0; 2400];
    for (p, dst) in key.sk.iter().zip(dk[..1152].as_chunks_mut::<384>().0) {
        poly::encode(p, dst);
    }
    dk[1152..2336].copy_from_slice(&ek);
    dk[2336..2368].copy_from_slice(&key.digest);
    dk[2368..].copy_from_slice(key.z.bytes());
    assert_eq!(
        h(&dk),
        hex("9a9ad7b1d349aebd64272a4a9a7deca30d83b4be65ce0468f87295025bfb4def")
    );
    // SHAKE256(z || 1088 zero bytes, 256) computed independently.
    assert_eq!(
        key.decapsulate(&ek, &[0; CT]).0,
        hex("14e7d96f2c26bf63c04c75276c1c6802b5332671f7de7d73baba967cb8210d16")
    );
}

#[test]
fn transform_matches_negacyclic_product() {
    let make =
        |k: usize| core::array::from_fn(|i| ((i * i * k + 13 * i + k) % poly::Q as usize) as u16);
    let mut a: Vector = core::array::from_fn(|i| make(7 + i));
    let mut b: Vector = core::array::from_fn(|i| make(19 + i));
    let mut expected = [0i64; 256];
    for (x, y) in a.iter_mut().zip(&mut b) {
        for (i, u) in x.iter().enumerate() {
            for (j, v) in y.iter().enumerate() {
                let c = *u as i64 * *v as i64;
                expected[(i + j) % 256] += if i + j < 256 { c } else { -c };
            }
        }
        ntt(x);
        ntt(y);
    }
    let mut p = dot(&a, &b);
    inverse(&mut p);
    assert_eq!(p, expected.map(|x| x.rem_euclid(poly::Q as i64) as u16));
}

#[test]
fn compression_rounds_at_all_boundaries() {
    fn check<const D: u32>() {
        for x in 0..poly::Q {
            let expected =
                ((x as f64 * (1 << D) as f64 / poly::Q as f64).round() as u16) % (1 << D);
            assert_eq!(compress::<D>(x), expected);
        }
        for y in 0..1 << D {
            assert_eq!(compress::<D>(expand::<D>(y)), y);
        }
    }
    check::<1>();
    check::<4>();
    check::<10>();
}
fn encapsulate(ek: &[u8; EK]) -> ([u8; CT], [u8; 32]) {
    let m = [0x87; 32];
    let mut input = [0; 64];
    input[..32].copy_from_slice(&m);
    input[32..].copy_from_slice(&h(ek));
    let material = g(&input);
    (
        encrypt(
            &poly::matrix(ek.last_chunk().unwrap()),
            ek,
            &m,
            material.last_chunk().unwrap(),
        ),
        *material.first_chunk().unwrap(),
    )
}
#[test]
fn entropy_failure_and_ciphertext_lengths() {
    assert!(
        Key::generate(&mut [0; EK], |seed| {
            seed[..7].fill(42);
            Err(std::io::ErrorKind::Other.into())
        })
        .is_err()
    );
    let k = Exchange::start().unwrap();
    let (ct, expected) = encapsulate(k.public());
    assert_eq!(k.complete(&ct).unwrap().bytes(), &expected);
    for n in [0, CT - 1, CT + 1] {
        assert!(
            Exchange::start()
                .unwrap()
                .complete(&[0; CT + 1][..n])
                .is_err()
        );
    }
}

#[test]
fn hybrid_order_and_classical_fallback() {
    let client = Hybrid::start().unwrap();
    let server = x25519::Exchange::start().unwrap();
    assert_eq!(&client.public()[EK..], client.component());
    let (ct, k) = encapsulate(client.public().first_chunk().unwrap());
    let mut reply = [0; CT + 32];
    reply[..CT].copy_from_slice(&ct);
    reply[CT..].copy_from_slice(server.public());
    let x = server.complete(client.component()).unwrap();
    let combined = client.complete(&reply).unwrap();
    assert_eq!(&combined.bytes()[..32], &k);
    assert_eq!(&combined.bytes()[32..], x.bytes());
    assert!(Hybrid::start().unwrap().complete(&[0; CT + 32]).is_err());
    assert!(
        Hybrid::start()
            .unwrap()
            .complete(&reply[..CT + 31])
            .is_err()
    );
    let client = Hybrid::start().unwrap();
    let server = x25519::Exchange::start().unwrap();
    let peer = *server.public();
    let expected = server.complete(client.component()).unwrap();
    assert_eq!(
        client.complete_component(&peer).unwrap().bytes(),
        expected.bytes()
    );
}
