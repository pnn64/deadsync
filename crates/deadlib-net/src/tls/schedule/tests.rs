use super::*;

fn bytes(s: &str) -> Vec<u8> {
    (0..s.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&s[i..i + 2], 16).unwrap())
        .collect()
}

#[test]
fn rfc8448_section_three() {
    // Encoded handshake messages and expected key material, with record framing removed.
    let mut t = Transcript::<Sha256>::default();
    t.push(&bytes(
        "010000c00303cb34ecb1e78163ba1c38c6dacb196a6dffa21a8d9912ec18a2ef6283024dece70000\
        06130113031302010000910000000b0009000006736572766572ff01000100000a00140012001d00\
        17001800190100010101020103010400230000003300260024001d002099381de560e4bd43d23d8e\
        435a7dbafeb3c06e51c13cae4d5413691e529aaf2c002b0003020304000d0020001e040305030603\
        020308040805080604010501060102010402050206020202002d00020101001c00024001",
    ));
    t.push(&bytes(
        "020000560303a6af06a4121860dc5e6e60249cd34c95930c8ac5cb1434dac155772ed3e269280013\
        0100002e00330024001d0020c9828876112095fe66762bdbf7c672e156d6cc253b833df1dd69b1b0\
        4e751f0f002b00020304",
    ));
    let mut h = t.handshake(
        &bytes("8bd4054fb55b9d63fdfbacf9f04b9f0d35e6d63f537563efd46272900f89492d"),
        None,
    );
    assert_eq!(
        h.client.bytes(),
        bytes("b3eddb126e067f35a780b3abf45e2d8f3b1a950738f52e9600746a0e27a55a21")
    );
    assert_eq!(
        h.server.bytes(),
        bytes("b67b7d690cc16c4e75e54213cb2d37b4e9c912bcded9105d42befd59d391ad38")
    );
    let keys = h.server.record_keys::<16>();
    assert_eq!(
        keys.key.as_slice(),
        bytes("3fce516009c21727d0f2e4e86ee403bc")
    );
    assert_eq!(keys.iv.as_slice(), bytes("5d313eb2671276ee13000b30"));
    for chunk in bytes(
        "080000240022000a00140012001d00170018001901000101010201030104001c0002400100000000\
        0b0001b9000001b50001b0308201ac30820115a003020102020102300d06092a864886f70d01010b\
        0500300e310c300a06035504031303727361301e170d3136303733303031323335395a170d323630\
        3733303031323335395a300e310c300a0603550403130372736130819f300d06092a864886f70d01\
        0101050003818d0030818902818100b4bb498f8279303d980836399b36c6988c0c68de55e1bdb826\
        d3901a2461eafd2de49a91d015abbc9a95137ace6c1af19eaa6af98c7ced43120998e187a80ee0cc\
        b0524b1b018c3e0b63264d449a6d38e22a5fda430846748030530ef0461c8ca9d9efbfae8ea6d1d0\
        3e2bd193eff0ab9a8002c47428a6d35a8d88d79f7f1e3f0203010001a31a301830090603551d1304\
        023000300b0603551d0f0404030205a0300d06092a864886f70d01010b05000381810085aad2a0e5\
        b9276b908c65f73a7267170618a54c5f8a7b337d2df7a594365417f2eae8f8a58c8f8172f9319cf3\
        6b7fd6c55b80f21a03015156726096fd335e5e67f2dbf102702e608ccae6bec1fc63a42a99be5c3e\
        b7107c3c54e9b9eb2bd5203b1c3b84e0a8b2f759409ba3eac9d91d402dcc0cc8f8961229ac9187b4\
        2b4de100000f000084080400805a747c5d88fa9bd2e55ab085a61015b7211f824cd484145ab3ff52\
        f1fda8477b0b7abc90db78e2d33a5c141a078653fa6bef780c5ea248eeaaa785c4f394cab6d30bbe\
        8d4859ee511f602957b15411ac027671459e46445c9ea58c181e818e95b8c3fb0bf3278409d3be15\
        2a3da5043e063dda65cdf5aea20d53dfacd42f74f3",
    )
    .chunks(13)
    {
        h.transcript.push(chunk);
    }
    let a = h
        .verify(
            &bytes("140000209b9b141d906337fbd2cbdce71df4deda4ab42c309572cb7fffee5454b78f0718")[4..],
            &[],
        )
        .unwrap();
    assert_eq!(
        a.client_finished.as_slice(),
        &bytes("14000020a8ec436d677634ae525ac1fcebe11a039ec17694fac6e98527b642f2edd5ce61")[4..]
    );
    assert_eq!(
        a.client.bytes(),
        bytes("9e40646ce79a7f9dc05af8889bce6552875afa0b06df0087f792ebb7c17504a5")
    );
    assert_eq!(
        a.server.bytes(),
        bytes("a11af9f05531f856ad47116b45a950328204b4f44bfb6b3a4b4f1f3fcb631643")
    );
    assert_eq!(
        a.exporter.bytes(),
        bytes("fe22f881176eda18eb8f44529e6792c50c9a3f89452f68d8ae311b4309d3cf50")
    );
    assert_eq!(
        a.resumption.bytes(),
        bytes("7df235f2031d2a051287d02b0241b0bfdaf86cc856231f2d5aba46c434ec196c")
    );
    assert_eq!(
        a.ticket(&[0, 0]).unwrap().bytes(),
        bytes("4ecd0eb6ec3b4d87f5d6028f922ca4c5851a277fd41311c9e62d2c9492e1c4f3")
    );
    assert!(a.ticket(&[0; 255]).is_some());
    assert!(a.ticket(&[0; 256]).is_none());
}

fn check<H: ScheduleHash>() {
    assert_eq!(H::EMPTY_HASH.as_ref(), H::default().finish().as_ref());
    let early = Hkdf::<H>::extract(None, H::ZERO.as_ref());
    assert_eq!(
        H::NO_PSK_SALT.as_ref(),
        derive(&early, b"derived", H::EMPTY_HASH.as_ref()).bytes()
    );

    let start = || {
        let mut t = Transcript::<H>::after_retry(b"initial", b"retry");
        t.push(b"second hello");
        t.push(b"server hello");
        t.handshake(&[7; 32], None)
    };
    let h = start();
    let mut tag = h.server.finished(&h.transcript.hash());
    for i in 0..H::LEN {
        tag.as_mut()[i] ^= 1;
        assert!(start().verify(tag.as_ref(), &[]).is_err());
        tag.as_mut()[i] ^= 1;
    }
    for n in [0, H::LEN - 1, H::LEN + 1] {
        let mut bad = tag.as_ref().to_vec();
        bad.resize(n, 0);
        assert!(start().verify(&bad, &[]).is_err());
    }
    let mut changed = start();
    changed.transcript.push(&[0]);
    assert!(changed.verify(tag.as_ref(), &[]).is_err());
    let normal = h.verify(tag.as_ref(), &[]).unwrap();
    let auth = start()
        .verify(tag.as_ref(), &[11, 0, 0, 4, 0, 0, 0, 0])
        .unwrap();
    assert_eq!(normal.client.bytes(), auth.client.bytes());
    assert_eq!(normal.server.bytes(), auth.server.bytes());
    assert_ne!(
        normal.client_finished.as_ref(),
        auth.client_finished.as_ref()
    );
    assert_ne!(normal.resumption.bytes(), auth.resumption.bytes());
    let psk = normal.ticket(&[1]).unwrap();
    let t = Transcript::<H>::default();
    assert_ne!(
        psk.binder(&t).as_ref(),
        psk.binder(&start().transcript).as_ref()
    );
    assert_ne!(normal.server.update().bytes(), auth.server.bytes());
}
#[test]
fn sha256_boundaries() {
    check::<Sha256>()
}
#[test]
fn sha384_boundaries() {
    check::<Sha384>()
}
