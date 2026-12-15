use super::*;

fn hex(s: &str) -> Vec<u8> {
    (0..s.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&s[i..i + 2], 16).unwrap())
        .collect()
}

#[test]
fn signature_diagnostics_identify_the_requested_scheme() {
    for id in 0x0804..=0x0806 {
        assert_eq!(
            rsa::certificate_scheme(proof_algorithm(id).unwrap()),
            Ok(id)
        );
    }
    for id in 0x0904..=0x0906 {
        assert_eq!(mldsa::scheme(proof_algorithm(id).unwrap()), Some(id));
    }
    assert_eq!(proof_algorithm(0x0807), Some(ed25519::ALGORITHM));
    for id in [0x0201, 0x0203, 0x0401, 0x0808, 0x0809, 0xffff] {
        assert!(proof_algorithm(id).is_none());
    }
}

#[test]
fn rfc6979_sample() {
    // Appendix A.2.5 and A.2.6. Cross-width hashes exercise truncation
    // and left padding before reducing the message representative.
    let key = hex(
        "0460fed4ba255a9d31c961eb74c6356d68c049b8923b61fa6ce669622e60f29fb67903fe1008b8bc99a41ae9e95628bc64f2f1b20c2d7e9f5177a3c294d4462299",
    );
    let r = hex("efd48b2aacb6a8fd1140dd9cd45e81d69d2c877b56aaf991c34d0ea84eaf3716");
    let s = hex("f7cb1c942d657c41d436c7a1b6e29f65f3e900dbb9aff4064dc4ab2f843acda8");
    assert!(p256::verify_ecdsa(&key, &Sha256::digest(b"sample"), &r, &s));
    assert!(!p256::verify_ecdsa(
        &key,
        &Sha256::digest(b"sample!"),
        &r,
        &s
    ));
    let r = hex("0eafea039b20e9b42309fb1d89e213057cbf973dc0cfc8f129edddc800ef7719");
    let s = hex("4861f0491e6998b9455193e34e7b0d284ddd7149a74b95b9261f13abde940954");
    assert!(p256::verify_ecdsa(&key, &Sha384::digest(b"sample"), &r, &s));
    assert!(!p256::verify_ecdsa(
        &key,
        &Sha384::digest(b"sample!"),
        &r,
        &s
    ));
    let key = hex(
        "04ec3a4e415b4e19a4568618029f427fa5da9a8bc4ae92e02e06aae5286b300c64def8f0ea9055866064a254515480bc138015d9b72d7d57244ea8ef9ac0c621896708a59367f9dfb9f54ca84b3f1c9db1288b231c3ae0d4fe7344fd2533264720",
    );
    let r = hex(
        "21b13d1e013c7fa1392d03c5f99af8b30c570c6f98d4ea8e354b63a21d3daa33bde1e888e63355d92fa2b3c36d8fb2cd",
    );
    let s = hex(
        "f3aa443fb107745bf4bd77cb3891674632068a10ca67e3d45db2266fa7d1feebefdc63eccd1ac42ec0cb8668a4fa0ab0",
    );
    assert!(p384::verify_ecdsa(&key, &Sha256::digest(b"sample"), &r, &s));
    assert!(!p384::verify_ecdsa(
        &key,
        &Sha256::digest(b"sample!"),
        &r,
        &s
    ));
    let r = hex(
        "94edbb92a5ecb8aad4736e56c691916b3f88140666ce9fa73d64c4ea95ad133c81a648152e44acf96e36dd1e80fabe46",
    );
    let s = hex(
        "99ef4aeb15f178cea1fe40db2603138f130e740a19624526203b6351d0a3a94fa329c145786e679e7b82c71a38628ac8",
    );
    assert!(p384::verify_ecdsa(&key, &Sha384::digest(b"sample"), &r, &s));
    assert!(!p384::verify_ecdsa(
        &key,
        &Sha384::digest(b"sample!"),
        &r,
        &s
    ));
}
#[test]
fn x_reduced_modulo_order() {
    // Construct Q with x=n+r. With a zero digest and s=r, the
    // verification point is Q, so comparing x directly would fail.
    let key = hex(
        "04ffffffff00000000ffffffffffffffffbce6faada7179e84f3b9cac2fc632554484f0c0fda434ef0a808458914f328715d7a545e198ac7eee31dffe861b5d23f",
    );
    assert!(p256::verify_ecdsa(&key, &[0; 32], &[3], &[3]));
    let key = hex(
        "04ffffffffffffffffffffffffffffffffffffffffffffffffc7634d81f4372ddf581a0db248b0a77aecec196accc52975674db71d55d1948b3c7d4c562474ad137465f9605bc7c67cb9fab6bf9f3ca2ef87d56a8d920568aa26f7eaf13ee70a45",
    );
    assert!(p384::verify_ecdsa(&key, &[0; 48], &[2], &[2]));
    let key = hex(
        "0401fffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffa51868783bf2f966b7fcc0148f709a5d03bb5c9b8899c47aebb6fb71e9138640a015c0208e578fd60af518df71031fbef12ced63df0aebf52d4a67eb460f7907f4e77748ed5dfa44f49035bad05d07d119cae1e855c8a9723eaff862aa896fbae2a8d",
    );
    assert!(p521::verify_ecdsa(&key, &[0; 64], &[1], &[1]));
}

#[test]
fn canonical_der() {
    for bad in [
        "0200",
        "020100",
        "0201ff",
        "02020001",
        "02810101",
        "0282000101",
        "0280",
    ] {
        assert_eq!(Reader(&hex(bad)).positive(), Err(Error::Der));
    }
    assert_eq!(Reader(&hex("02020080")).positive().unwrap(), [128]);
    assert!(Reader(&hex("030201ff")).bits().is_err());
    assert!(Reader(&hex("300000")).only(0x30).is_err());
    for (header, n) in [
        ("047f", 127),
        ("048180", 128),
        ("0481ff", 255),
        ("04820100", 256),
        ("0482fffe", 65534),
    ] {
        let mut b = hex(header);
        b.resize(b.len() + n, 0);
        assert_eq!(Reader(&b).only(4).unwrap().len(), n);
        b.pop();
        assert_eq!(Reader(&b).only(4), Err(Error::Der));
    }
}
#[test]
fn extension_handling() {
    let mut ext = Extensions::default();
    let san = hex("300b30090603551d1104023000");
    ext.parse::<false>(&san).unwrap();
    assert_eq!(ext.names, Some(&[][..]));
    assert_eq!(ext.parse::<false>(&san), Err(Error::DuplicateExtension));
    let unknown = hex("300c300a0603551d7f0101ff0400");
    assert_eq!(ext.parse::<false>(&unknown), Err(Error::CriticalExtension));
    ext.parse::<true>(&unknown).unwrap();
    let ignored = hex("300c300a0603551d7f0101000400");
    ext.parse::<false>(&ignored).unwrap();
    let malformed = hex("300c300a0603551d7f0101010400");
    assert_eq!(ext.parse::<false>(&malformed), Err(Error::Der));
}

#[test]
fn signed_certificate_and_server_proof() {
    // Disposable self-signed P-256 fixture generated with OpenSSL. Only
    // verify the signatures here. Its lifetime and trust are irrelevant.
    let mut der = hex(
        "3082018e30820134a003020102020107300a06082a8648ce3d040302301b3119301706035504030c\
        104465616453796e632066697874757265301e170d3236313231333135333431385a170d32363132\
        31343135333431385a301b3119301706035504030c104465616453796e6320666978747572653059\
        301306072a8648ce3d020106082a8648ce3d03010703420004789f416111f447a27c8a433f53bc01\
        70f3f69b2071a1328d0097f8ff8dbefb3c3d45bb020b56c19f60fa8182fc83afa908f5b65d5a6564\
        a67ca0e69ea16d324aa3693067301d0603551d0e0416041493369bb984d6857dc2439892af238c80\
        0ada18c6301f0603551d2304183016801493369bb984d6857dc2439892af238c800ada18c6300f06\
        03551d130101ff040530030101ff30140603551d11040d300b82096c6f63616c686f7374300a0608\
        2a8648ce3d0403020348003045022100cafdc4921a0bddc5d483dba9a251942c6ad2e1d20afec915\
        771af37f16098fd902206d5decf44bc3138b25f62018f208e39ffa014a694b2edad0df794681b098\
        8dcb",
    );
    let mut proof = hex(
        "04030046304402205e0bbe55a7b552a358b796e8ec02fb9dd875b1abf355b8fee45a1fcc5c450259\
        022045b10fd73aea3f7ab82de08ff8dc799dbbb8dfb36cd6dbf2df853576c7152e23",
    );
    let cert = Certificate::parse(&der).unwrap();
    assert_eq!(cert.issuer, cert.subject);
    assert_eq!(cert.serial, [7]);
    assert!(!cert.validity.is_empty());
    assert!(cert.extensions.names.is_some());
    cert.check_signature(&cert).unwrap();
    cert.server_verify(&[0x42; 32], &proof).unwrap();
    assert_eq!(
        cert.server_verify(&[0x43; 32], &proof),
        Err(Error::Signature)
    );
    // The TLS vector is complete, but the enclosed signature is not.
    for value in [&[4, 3, 0, 0][..], &[4, 3, 0, 1, 48], &[4, 3, 0, 2, 48, 0]] {
        assert_eq!(
            cert.server_verify(&[0x42; 32], value),
            Err(Error::Signature)
        );
    }
    proof[0] = 5;
    assert_eq!(
        cert.server_verify(&[0x42; 32], &proof),
        Err(Error::Unsupported)
    );
    for n in 0..der.len() {
        assert!(Certificate::parse(&der[..n]).is_err());
    }
    *der.last_mut().unwrap() ^= 1;
    let altered = Certificate::parse(&der).unwrap();
    assert_eq!(altered.check_signature(&altered), Err(Error::Signature));
}

#[test]
fn server_authentication() {
    // Disposable CA and leaf generated with tools/tls-reference/run.py.
    let ca = hex(concat!(
        "308201a73082014da00302010202146e8010a5cc564ac1b2332db90d3e442227e19fdb300a06082a8648ce3d04030230",
        "21311f301d06035504030c164465616453796e63206c6f63616c2074657374204341301e170d32363132313331363031",
        "30305a170d3236313231343136303130305a3021311f301d06035504030c164465616453796e63206c6f63616c207465",
        "73742043413059301306072a8648ce3d020106082a8648ce3d030107034200043ed4b008393a1004f78f060de21e9b79",
        "39c4d251b598247b7c90568ea24a7b51eab3d6d49f5cea3a5e78d52f5b39170e572449ad895b17e63a60bd5ef301743a",
        "a3633061301d0603551d0e04160414c45f1fb5b5659e8cec29ea12d3bf0cadbd629965301f0603551d23041830168014",
        "c45f1fb5b5659e8cec29ea12d3bf0cadbd629965300f0603551d130101ff040530030101ff300e0603551d0f0101ff04",
        "0403020106300a06082a8648ce3d040302034800304502210099b30831782ce9cf16874d8533e05c613d118762981b9f",
        "36bc99934d474fc78302204b72f81fd680dfa5424a35f6b43cc41b8e23a155f109a821e8871bc32681cf8a",
    ));
    let leaf = hex(concat!(
        "308201b73082015da003020102020102300a06082a8648ce3d0403023021311f301d06035504030c164465616453796e",
        "63206c6f63616c2074657374204341301e170d3236313231333136303130305a170d3236313231343136303130305a30",
        "143112301006035504030c096c6f63616c686f73743059301306072a8648ce3d020106082a8648ce3d03010703420004",
        "96139709c70dfce59c6303402301a9b1ffef2194f7c8d06ea7eff71f23a4ae59f7e3b4873a9700a31a16a4737edb93db",
        "4a4d7c35b006d6dda11d509b77f4c755a3819230818f300c0603551d130101ff04023000300e0603551d0f0101ff0404",
        "0302078030130603551d25040c300a06082b06010505070301301a0603551d110413301182096c6f63616c686f737487",
        "047f000001301d0603551d0e04160414dd82a4e78ed2b04a1070ef04e1977c1193068096301f0603551d230418301680",
        "14c45f1fb5b5659e8cec29ea12d3bf0cadbd629965300a06082a8648ce3d04030203480030450220795617154081aa9c",
        "c52b0da34fd51ea2efe23a7271c27118ba98ab443c70866b022100dd300013a69a79c08ffff56b55ce2a4b9d77368014",
        "7c333fddb28a7f5f73005d",
    ));
    let root = Anchor::from_der(&ca).unwrap();
    let cert = Certificate::parse(&leaf).unwrap();
    let start = 1797177660;
    let end = start + 86400;
    let verify = |name, now| cert.verify_server(name, now, &[], &[root]);
    verify("LOCALHOST.", start).unwrap();
    verify("127.0.0.1", end).unwrap();
    assert_eq!(
        verify("localhost", start - 1),
        Err(Error::NotYetValid(start))
    );
    assert_eq!(verify("localhost", end + 1), Err(Error::Expired(end)));
    assert_eq!(verify("localhost.test", start), Err(Error::Name));
    assert_eq!(verify("::1", start), Err(Error::Name));
    assert_eq!(cert.check_role(start, 1, 1), Err(Error::LeafAsCa));
    // The peer cannot make a root trusted by sending it in the chain.
    assert_eq!(
        cert.verify_server("localhost", start, &[&ca], ROOTS),
        Err(Error::UnknownIssuer)
    );
    assert_eq!(
        Certificate::parse(&ca)
            .unwrap()
            .verify_server("localhost", start, &[], &[root]),
        Err(Error::CaAsLeaf)
    );
    // Distinguish an absent extension from an empty list. A failing
    // issuer keeps its position even when a different issuer was tried first.
    let mut restricted = Certificate::parse(&ca).unwrap();
    restricted.extensions.extended_usage = Some(&[]);
    assert_eq!(restricted.check_role(start, 1, 3), Err(Error::EmptyUsage));
    let client = [6, 8, 43, 6, 1, 5, 5, 7, 3, 2];
    let server = [6, 8, 43, 6, 1, 5, 5, 7, 3, 1];
    restricted.extensions.extended_usage = Some(&client);
    assert_eq!(restricted.check_role(start, 1, 3), Err(Error::Usage(3)));
    let both = [client, server].concat();
    restricted.extensions.extended_usage = Some(&both);
    restricted.check_role(start, 1, 3).unwrap();
    let mut broken = leaf;
    *broken.last_mut().unwrap() ^= 1;
    assert_eq!(
        Certificate::parse(&broken)
            .unwrap()
            .verify_server("localhost", start, &[], &[root]),
        Err(Error::Signature)
    );
}

#[test]
fn rfc6979_sha512_and_p521() {
    // RFC 6979 A.2.5 through A.2.7. Short digests are left-padded
    // and longer digests use their leftmost order-width bits.
    let key = hex(
        "0460fed4ba255a9d31c961eb74c6356d68c049b8923b61fa6ce669622e60f29fb67903fe1008b8bc99a41ae9e95628bc64f2f1b20c2d7e9f5177a3c294d4462299",
    );
    let r = hex("8496a60b5e9b47c825488827e0495b0e3fa109ec4568fd3f8d1097678eb97f00");
    let s = hex("2362ab1adbe2b8adf9cb9edab740ea6049c028114f2460f96554f61fae3302fe");
    assert!(p256::verify_ecdsa(&key, &sha512(b"sample"), &r, &s));
    assert!(!p256::verify_ecdsa(&key, &sha512(b"test"), &r, &s));
    let key = hex(
        "04ec3a4e415b4e19a4568618029f427fa5da9a8bc4ae92e02e06aae5286b300c64def8f0ea9055866064a254515480bc138015d9b72d7d57244ea8ef9ac0c621896708a59367f9dfb9f54ca84b3f1c9db1288b231c3ae0d4fe7344fd2533264720",
    );
    let r = hex(
        "ed0959d5880ab2d869ae7f6c2915c6d60f96507f9cb3e047c0046861da4a799cfe30f35cc900056d7c99cd7882433709",
    );
    let s = hex(
        "512c8cceee3890a84058ce1e22dbc2198f42323ce8aca9135329f03c068e5112dc7cc3ef3446defceb01a45c2667fdd5",
    );
    assert!(p384::verify_ecdsa(&key, &sha512(b"sample"), &r, &s));
    assert!(!p384::verify_ecdsa(&key, &sha512(b"test"), &r, &s));
    let key = hex(
        "0401894550d0785932e00eaa23b694f213f8c3121f86dc97a04e5a7167db4e5bcd371123d46e45db6b5d5370a7f20fb633155d38ffa16d2bd761dcac474b9a2f5023a400493101c962cd4d2fddf782285e64584139c2f91b47f87ff82354d6630f746a28a0db25741b5b34a828008b22acc23f924faafbd4d33f81ea66956dfeaa2bfdfcf5",
    );
    let r = hex(
        "01511bb4d675114fe266fc4372b87682baecc01d3cc62cf2303c92b3526012659d16876e25c7c1e57648f23b73564d67f61c6f14d527d54972810421e7d87589e1a7",
    );
    let s = hex(
        "004a171143a83163d6df460aaf61522695f207a58b95c0644d87e52aa1a347916e4f7a72930b1bc06dbe22ce3f58264afd23704cbb63b29b931f7de6c9d949a7ecfc",
    );
    assert!(p521::verify_ecdsa(&key, &Sha256::digest(b"sample"), &r, &s));
    assert!(!p521::verify_ecdsa(&key, &Sha256::digest(b"test"), &r, &s));
    let r = hex(
        "01ea842a0e17d2de4f92c15315c63ddf72685c18195c2bb95e572b9c5136ca4b4b576ad712a52be9730627d16054ba40cc0b8d3ff035b12ae75168397f5d50c67451",
    );
    let s = hex(
        "01f21a3cee066e1961025fb048bd5fe2b7924d0cd797babe0a83b66f1e35eeaf5fde143fa85dc394a7dee766523393784484bdf3e00114a1c857cde1aa203db65d61",
    );
    assert!(p521::verify_ecdsa(&key, &Sha384::digest(b"sample"), &r, &s));
    assert!(!p521::verify_ecdsa(&key, &Sha384::digest(b"test"), &r, &s));
    let r = hex(
        "00c328fafcbd79dd77850370c46325d987cb525569fb63c5d3bc53950e6d4c5f174e25a1ee9017b5d450606add152b534931d7d4e8455cc91f9b15bf05ec36e377fa",
    );
    let s = hex(
        "00617cce7cf5064806c467f678d3b4080d6f1cc50af26ca209417308281b68af282623eaa63e5b5c0723d8b8c37ff0777b1a20f8ccb1dccc43997f1ee0e44da4a67a",
    );
    assert!(p521::verify_ecdsa(&key, &sha512(b"sample"), &r, &s));
    assert!(!p521::verify_ecdsa(&key, &sha512(b"test"), &r, &s));
}
