use super::*;

#[test]
fn certificate_parameters() {
    let mut alg = RSA_ENCRYPTION.to_vec();
    for oid in 11..=13 {
        alg[10] = oid;
        let scheme = (u16::from(oid) - 7) << 8 | 1;
        assert_eq!(certificate_scheme(&alg), Ok(scheme));
        assert_eq!(certificate_scheme(&alg[..11]), Ok(scheme));
        assert!(certificate_scheme(&alg[..12]).is_err());
    }
    let pss = [
        6, 9, 42, 134, 72, 134, 247, 13, 1, 1, 10, 48, 52, 160, 15, 48, 13, 6, 9, 96, 134, 72, 1,
        101, 3, 4, 2, 1, 5, 0, 161, 28, 48, 26, 6, 9, 42, 134, 72, 134, 247, 13, 1, 1, 8, 48, 13,
        6, 9, 96, 134, 72, 1, 101, 3, 4, 2, 1, 5, 0, 162, 3, 2, 1, 32,
    ];
    assert_eq!(certificate_scheme(&pss), Ok(0x0804));
    for i in 0..pss.len() {
        let mut bad = pss;
        bad[i] ^= 1;
        assert!(certificate_scheme(&bad).is_err());
        assert!(certificate_scheme(&pss[..i]).is_err());
    }
}

#[test]
fn exact_padding() {
    let hash = Sha256::digest(b"abc");
    let mut encoded = [255; 256];
    encoded[..2].copy_from_slice(&[0, 1]);
    encoded[204..224].copy_from_slice(&[
        0, 48, 49, 48, 13, 6, 9, 96, 134, 72, 1, 101, 3, 4, 2, 1, 5, 0, 4, 32,
    ]);
    encoded[224..].copy_from_slice(&hash);
    assert!(pkcs1(&encoded, 1, &hash));
    for i in 0..encoded.len() {
        let mut bad = encoded;
        bad[i] ^= 1;
        assert!(!pkcs1(&bad, 1, &hash));
    }

    // For 2049 bits, the leading byte is outside the masked DB.
    // The test encoding uses a fixed salt and an independent MGF1 loop.
    for salt_len in [0, 31, 32, 33] {
        let mut data = vec![0; 8];
        data.extend(hash);
        data.extend(vec![17; salt_len]);
        let h = Sha256::digest(&data);
        let mut block = [0; 257];
        block[256] = 0xbc;
        block[224..256].copy_from_slice(&h);
        block[223 - salt_len] = 1;
        block[224 - salt_len..224].fill(17);
        for i in 0..7u32 {
            let mut input = h.to_vec();
            input.extend(i.to_be_bytes());
            for (dst, m) in block[1 + 32 * i as usize..224]
                .iter_mut()
                .zip(Sha256::digest(&input))
            {
                *dst ^= m;
            }
        }
        let mut valid = block;
        assert_eq!(
            pss(&mut valid, 2049, Sha256::digest, b"abc"),
            salt_len == 32
        );
        for i in [0, 1, 191, 223, 224, 255, 256] {
            let mut bad = block;
            bad[i] ^= 1;
            assert!(!pss(&mut bad, 2049, Sha256::digest, b"abc"));
        }
    }
}

#[test]
fn signed_server_proofs() {
    // A disposable OpenSSL key signed the same message both ways.
    // Only the PSS encoding is valid for a TLS 1.3 CertificateVerify.
    fn hex(input: &str) -> Vec<u8> {
        (0..input.len())
            .step_by(2)
            .map(|i| u8::from_str_radix(&input[i..i + 2], 16).unwrap())
            .collect()
    }
    fn cert(spki: &[u8]) -> Certificate<'_> {
        Certificate {
            spki,
            extensions: Default::default(),
            signed: &[],
            signature_algorithm: &[],
            signature: &[],
            serial: &[],
            issuer: &[],
            validity: &[],
            subject: &[],
        }
    }
    let spki = hex(concat!(
        "30820122300d06092a864886f70d01010105000382010f003082010a0282010100b4b49b7071cc271f3db6c88e7fff70",
        "be1d572836166995bb4fba9dd35ba0ef89b9f46bff1baf0ebccf5d37422ca174d90c6288e4e2608a05b59a70cc1dd30c",
        "0e5d8b0912436beda4a9cd3cc2c2d10312fefc235a3b24510a50d22023df1578136be346d682d0ea932f58fa9dd0b434",
        "5eec49dbe2ca8dc12e022a8de1b3e1aafaca22a9f5f5f764c4fae3e6cdb6ead57e9ca10912a40e51c05125282e541304",
        "1def95bd45f4805b3e611a1c9043b3daa106e1e4d8992db0297b4e3921446c6275f5dd95fb713036fea0d8eb0c6830c5",
        "ab3f718e852ba3c723ddf7e0c3f8b24d30d08b3984710376a04485e27eb98ea2a2df4470d540568adcde5b0d51c2987e",
        "7d0203010001",
    ));
    let pkcs = hex(concat!(
        "83ef23b4bbe486de7e013b19caa14a12f3d7c1d6f103012c70860311b7152e62d42aea4aeab0f53274527d61cc07c80e",
        "9523251fd5a8bed079be6f6d4854cf1443a8b1866207a3778c480600c46e05474e793cda2ec60824298ddede10aaf8b8",
        "6b34ff0a8355857ed3563af6a551fb5ff08319756e543a4d875ccee73daa2ce6b531e9486de4e15973f3a1c5369a5134",
        "1672aa51241a9be45ac7e46e49611a24dd38e4a5303191c899be0d6501ab24e31f636d0fed4110b14a1b5be9efe73105",
        "7c8ff5ab93509eca8bf613163c55b2a4764f2ab33989d28ebc0f1616eaa24f13489f5df66effcb55a33f4767fa301587",
        "19bdc2a90da1f46185df579c279daa8d",
    ));
    let pss = hex(concat!(
        "00cde425dc4168eb51c88b4e880750e7ac705a95c57954e6dea00fbc9795fa28ef5c676621e797bba7993c7212096a2e",
        "bf4bd6d40dd93a5c8298a11bb0f310790ef90dda25b1554a3a3bf0bc3923e704b676e78b9d249100d275f5a8338f7ab1",
        "b98f6305c03f0b1aa2c64c67ec62a367c791705e7d4b3972e40da1abb664e76867ec9e6a1447e6590a3029dc477eae17",
        "950a84eed6c81ef98a1d79acd88a95b68b12e2be94f0735413669a9919342ce6d01e4a56e5dc6dc55a15bb83cd010ebc",
        "e198184692ed3ff222400c0c4cdf454d898fec5f599128c61677765927aa43b23309e8bb9109e77c1efa0f5517d8686d",
        "16dc95345783988deceacf4097075658",
    ));
    let hash = [17; 32];
    let mut msg = vec![32; 64];
    msg.extend_from_slice(b"TLS 1.3, server CertificateVerify\0");
    msg.extend(hash);
    let server = cert(&spki);
    for (scheme, sig) in [(0x0401u16, &pkcs), (0x0804, &pss)] {
        server.rsa(scheme, &msg, sig).unwrap();
        let mut wire = scheme.to_be_bytes().to_vec();
        wire.extend(256u16.to_be_bytes());
        wire.extend(sig);
        assert_eq!(server.server_verify(&hash, &wire).is_ok(), scheme == 0x0804);
        assert!(server.server_verify(&[0; 32], &wire).is_err());
        assert!(server.rsa(scheme, &msg, &sig[1..]).is_err());
        assert!(server.rsa(scheme, &msg, &[255; 256]).is_err());
        assert!(server.rsa(0x0809, &msg, sig).is_err());
        assert!(server.rsa(0x0501, &msg, sig).is_err());
    }
    for i in 0..spki.len() {
        assert!(cert(&spki[..i]).rsa(0x0804, &msg, &pss).is_err());
    }
    let mut bad = spki;
    let last = bad.len() - 1;
    bad[last] &= 254;
    assert!(cert(&bad).rsa(0x0804, &msg, &pss).is_err());
}
