use super::*;

fn bytes(s: &str) -> [u8; 32] {
    assert_eq!(s.len(), 64);
    core::array::from_fn(|i| u8::from_str_radix(&s[i * 2..i * 2 + 2], 16).unwrap())
}

fn seeded(input: [u8; 32]) -> Exchange {
    Exchange::generate(|out| {
        *out = input;
        Ok(())
    })
    .unwrap()
}

#[test]
fn rfc7748_exchange() {
    let alice = seeded(bytes(
        "77076d0a7318a57d3c16c17251b26645df4c2f87ebc0992ab177fba51db92c2a",
    ));
    let bob = seeded(bytes(
        "5dab087e624a8a4b79e17f8b83800ee66f3bb1292618b6fd1c2f8b27ff88e0eb",
    ));
    let a = *alice.public();
    let b = *bob.public();
    assert_eq!(
        a,
        bytes("8520f0098930a754748b7ddcb43ef75a0dbf3a0d26381af4eba4a98eaa9b4e6a")
    );
    assert_eq!(
        b,
        bytes("de9edb7d7b7dc1b4d35b61c2ece435373f8343c85b78674dadfc7e146f882b4f")
    );
    let shared = bytes("4a5d9d5ba4ce2de1728e3bf480350f25e07e21c947d19e3376f09b3c1e161742");
    assert_eq!(alice.complete(&b).unwrap().bytes(), &shared);
    assert_eq!(bob.complete(&a).unwrap().bytes(), &shared);
}

#[test]
fn rfc7748_iterations() {
    let mut k = Field::BASE.encode();
    let mut u = k;
    for i in 1..=1000 {
        let next = *seeded(k).complete(&u).unwrap().bytes();
        u = k;
        k = next;
        if i == 1 {
            assert_eq!(
                k,
                bytes("422c8e7a6227d7bca1350b3e2bb7279f7897b87bb6854b783c60e80311ae3079")
            );
        }
    }
    assert_eq!(
        k,
        bytes("684cf59ba83309552800ef566f2f4d3c1c3887c49360e3875f2eb94d99532c51")
    );
}

#[test]
fn rfc8448_server_share() {
    let server = seeded(bytes(
        "b1580eeadf6dd589b8ef4f2d5652578cc810e9980191ec8d058308cea216a21e",
    ));
    assert_eq!(
        server.public(),
        &bytes("c9828876112095fe66762bdbf7c672e156d6cc253b833df1dd69b1b04e751f0f")
    );
    let client = bytes("99381de560e4bd43d23d8e435a7dbafeb3c06e51c13cae4d5413691e529aaf2c");
    assert_eq!(
        server.complete(&client).unwrap().bytes(),
        &bytes("8bd4054fb55b9d63fdfbacf9f04b9f0d35e6d63f537563efd46272900f89492d")
    );
}

#[test]
fn scalar_and_coordinate_masks() {
    let mut altered = [0; 32];
    altered[0] = 7;
    altered[31] = 192;
    assert_eq!(seeded([0; 32]).public(), seeded(altered).public());
    for i in 0..=18 {
        let mut u = [0; 32];
        u[0] = i;
        let mut plus_p = [255; 32];
        plus_p[0] = 237 + i;
        plus_p[31] = 127;
        for high_bit in [0, 128] {
            plus_p[31] = 127 | high_bit;
            assert_eq!(Field::decode(&plus_p).encode(), u);
            let derived = |peer: &[u8]| seeded([0x83; 32]).complete(peer).map(|s| *s.bytes());
            assert_eq!(derived(&plus_p), derived(&u));
        }
    }
}

#[test]
fn rejects_low_order_and_wrong_lengths() {
    let mut one = [0; 32];
    one[0] = 1;
    let mut minus_one = [255; 32];
    minus_one[0] = 236;
    minus_one[31] = 127;
    for mut u in [
        [0; 32],
        one,
        minus_one,
        bytes("e0eb7a7c3b41b8ae1656e3faf19fc46ada098deb9c32b1fd866205165f49b800"),
        bytes("5f9c95bca3508c24b1d0b1559c83ef5b04445cc4581c8e86d8224eddd09f1157"),
    ] {
        assert!(seeded([5; 32]).complete(&u).is_err());
        u[31] |= 128;
        assert!(seeded([5; 32]).complete(&u).is_err());
    }
    for n in [0, 1, 31, 33, 64, 255] {
        assert!(seeded([5; 32]).complete(&[9; 255][..n]).is_err());
    }
}

#[test]
fn entropy_failure_stops_generation() {
    let result = Exchange::generate(|out| {
        out[..3].fill(7);
        Err(std::io::ErrorKind::Other.into())
    });
    assert!(result.is_err());
}

#[test]
fn fresh_os_keys_agree() {
    let a = Exchange::start().unwrap();
    let b = Exchange::start().unwrap();
    assert_ne!(a.public(), b.public());
    let public = *a.public();
    assert_eq!(
        a.complete(b.public()).unwrap().bytes(),
        b.complete(&public).unwrap().bytes()
    );
}
