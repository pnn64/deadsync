#[cfg(feature = "allocations")]
#[path = "../serial-reference/allocations.rs"]
mod counter;
#[cfg(all(
    not(feature = "allocations"),
    any(windows, all(target_arch = "x86_64", target_os = "linux"))
))]
#[path = "../serial-reference/cycles.rs"]
mod counter;

#[allow(dead_code, unused_imports)]
#[path = "../../crates/deadlib-net/src/tls/p256/mod.rs"]
mod p256;
#[allow(dead_code, unused_imports)]
#[path = "../../crates/deadlib-net/src/tls/p384/mod.rs"]
mod p384;
#[allow(dead_code)]
#[path = "../../crates/deadlib-net/src/tls/p521/mod.rs"]
mod p521;
#[allow(dead_code)]
#[path = "../../crates/deadlib-net/src/tls/x25519/mod.rs"]
mod x25519;
#[allow(dead_code)]
#[path = "../../crates/deadlib-net/src/tls/x509/mod.rs"]
mod x509;
use rustls::{
    DigitallySignedStruct, RootCertStore, SignatureScheme,
    client::{WebPkiServerVerifier, danger::ServerCertVerifier},
    crypto::{
        aws_lc_rs::default_provider, verify_tls12_signature, verify_tls13_signature,
        verify_tls13_signature_with_raw_key,
    },
    internal::msgs::codec::Codec,
    pki_types::{CertificateDer, PrivatePkcs8KeyDer, UnixTime},
};
use std::{fs, hint::black_box};
use x509::Certificate;

fn signed(scheme: SignatureScheme, sig: &[u8]) -> DigitallySignedStruct {
    let mut encoded = Vec::new();
    scheme.encode(&mut encoded);
    (sig.len() as u16).encode(&mut encoded);
    encoded.extend_from_slice(sig);
    DigitallySignedStruct::read_bytes(&encoded).unwrap()
}

#[path = "mldsa_peer.rs"]
mod mldsa_peer;

pub(super) fn compare<const ID: u16>() {
    if std::env::var_os("REQUIRE_TLS_CANDIDATE").is_some() {
        std::process::exit(2);
    }
    let family = match ID {
        0x0603 => "p521",
        0x0807 => "ed25519",
        0x0904 => "mldsa44",
        0x0905 => "mldsa65",
        0x0906 => "mldsa87",
        _ => unreachable!(),
    };
    if ID == 0x0603 {
        matrix();
    }
    let (ca, leaf, pk) = if ID >= 0x0904 {
        mldsa_peer::issue(ID)
    } else {
        (
            fs::read("ca.der").unwrap(),
            fs::read("leaf.der").unwrap(),
            fs::read("key.der").unwrap(),
        )
    };
    let batch = if ID == 0x0807 { 32 } else { 8 };
    let cert = Certificate::parse(&leaf).unwrap();
    let issuer = Certificate::parse(&ca).unwrap();
    issuer.check_signature(&issuer).unwrap();
    cert.check_signature(&issuer).unwrap();
    let anchors = [x509::Anchor::from_der(&ca).unwrap()];
    let now = UnixTime::now();
    let name = "localhost".try_into().unwrap();
    let der = CertificateDer::from(leaf.as_slice());
    let mut store = RootCertStore::empty();
    store.add(ca.as_slice().into()).unwrap();
    let verifier =
        WebPkiServerVerifier::builder_with_provider(store.into(), default_provider().into())
            .build()
            .unwrap();
    let old =
        || verifier.verify_server_cert(black_box(&der), &[], black_box(&name), &[], black_box(now));
    let new = || {
        Certificate::parse(black_box(&leaf)).unwrap().verify_server(
            black_box("localhost"),
            black_box(now.as_secs()),
            &[],
            black_box(&anchors),
        )
    };
    old().unwrap();
    new().unwrap();
    let mut changed = leaf.clone();
    *changed.last_mut().unwrap() ^= 1;
    assert!(
        verifier
            .verify_server_cert(&changed.as_slice().into(), &[], &name, &[], now)
            .is_err()
    );
    assert!(
        Certificate::parse(&changed)
            .unwrap()
            .verify_server("localhost", now.as_secs(), &[], &anchors)
            .is_err()
    );
    let measure = std::env::args().nth(1).is_some();
    #[cfg(any(windows, all(target_arch = "x86_64", target_os = "linux")))]
    if measure {
        counter::compare(
            &format!("{family}_chain"),
            batch,
            || {
                black_box(old().unwrap());
            },
            || {
                new().unwrap();
            },
        );
    }
    let provider = default_provider();
    let algs = &provider.signature_verification_algorithms;
    let key = provider
        .key_provider
        .load_private_key(PrivatePkcs8KeyDer::from(pk).into())
        .unwrap();
    let scheme = SignatureScheme::from(ID);
    let signer = key.choose_scheme(&[scheme]).unwrap();
    for work in ["tls12", "tls13", "bad"] {
        if ID >= 0x0904 && work == "tls12" {
            continue;
        }
        let label = format!("{family}_{work}");
        let tls12 = work == "tls12";
        let invalid = work == "bad";
        let verify = |cert: &Certificate<'_>, msg: &[u8], sig: &[u8]| {
            if ID >= 0x0904 {
                cert.mldsa(ID, msg, sig)
            } else if ID == 0x0603 {
                cert.ecdsa(0x0603, msg, sig, !tls12)
            } else {
                cert.ed25519(msg, sig)
            }
        };
        let reference = if tls12 {
            verify_tls12_signature
        } else {
            verify_tls13_signature
        };
        let mut samples = Vec::new();
        for i in 0..64u8 {
            let mut msg = if tls12 {
                // ClientRandom, ServerRandom and an X25519 ServerKeyExchange.
                let mut m = vec![i; 64];
                m.extend([3, 0, 29, 32]);
                m.extend([9; 32]);
                m
            } else {
                let mut m = vec![32u8; 64];
                m.extend_from_slice(b"TLS 1.3, server CertificateVerify\0");
                m.extend(vec![i; if i % 2 == 0 { 32 } else { 48 }]);
                m
            };
            let mut sig = signer.sign(&msg).unwrap();
            if invalid {
                // Change a low scalar byte in DER or flip a byte in R or the challenge.
                let offset = i as usize % 32;
                let at = if ID == 0x0603 {
                    sig.len() - 1 - offset
                } else {
                    offset
                };
                sig[at] ^= 1;
            }
            let dss = signed(scheme, &sig);
            if ID == 0x0807 && i == 0 && tls12 {
                key_formats(&leaf, &msg, &sig);
            }
            if ID >= 0x0904 && i == 0 && !invalid {
                assert!(verify_tls12_signature(&msg, &der, &dss, algs).is_err());
                ml_cases(&leaf, ID, &msg, &sig);
            }
            assert_eq!(reference(&msg, &der, &dss, algs).is_ok(), !invalid);
            assert_eq!(verify(&cert, &msg, &sig).is_ok(), !invalid);
            if !tls12 {
                let wire = dss.get_encoding();
                let hash = &msg[64 + b"TLS 1.3, server CertificateVerify\0".len()..];
                assert_eq!(cert.server_verify(hash, &wire).is_ok(), !invalid);
                assert!(cert.server_verify(hash, &wire[..wire.len() - 1]).is_err());
            }
            msg[0] ^= 1;
            assert!(reference(&msg, &der, &dss, algs).is_err());
            assert!(verify(&cert, &msg, &sig).is_err());
            msg[0] ^= 1;
            samples.push((msg, sig, dss));
        }
        #[cfg(any(windows, all(target_arch = "x86_64", target_os = "linux")))]
        if measure {
            let (mut i, mut j) = (0, 0);
            counter::compare(
                &label,
                batch,
                || {
                    let (m, _, dss) = &samples[i % 64];
                    i += 1;
                    black_box(
                        reference(black_box(m), black_box(&der), black_box(dss), algs).is_ok(),
                    );
                },
                || {
                    let (m, sig, _) = &samples[j % 64];
                    j += 1;
                    black_box(
                        verify(
                            &Certificate::parse(black_box(&leaf)).unwrap(),
                            black_box(m),
                            black_box(sig),
                        )
                        .is_ok(),
                    );
                },
            );
        }
        eprintln!("{label} matched 64 signatures and message changes");
    }
}
// WebPKI matches the outer algorithm identifier. AWS-LC also recognizes
// one wrapped key inside the subjectPublicKey bit string.
pub(super) fn key_formats(leaf: &[u8], msg: &[u8], sig: &[u8]) {
    const ALG: &[u8] = &[48, 5, 6, 3, 43, 101, 112];
    const NULL: &[u8] = &[48, 7, 6, 3, 43, 101, 112, 5, 0];
    let wrap = |alg: &[u8], bytes: &[u8]| {
        assert!(alg.len() + 3 + bytes.len() < 128);
        [
            &[48, (alg.len() + 3 + bytes.len()) as u8][..],
            alg,
            &[3, 1 + bytes.len() as u8, 0],
            bytes,
        ]
        .concat()
    };
    let spki = Certificate::parse(leaf).unwrap().spki;
    let key = &spki[12..];
    assert_eq!(wrap(ALG, key), spki);
    let algs = default_provider().signature_verification_algorithms;
    let proof = signed(SignatureScheme::ED25519, sig);
    for (spki, expected) in [
        (wrap(ALG, spki), true),
        (wrap(ALG, &[spki, &[0]].concat()), true),
        (wrap(ALG, &wrap(ALG, spki)), false),
        (wrap(NULL, key), false),
        (wrap(ALG, &wrap(NULL, key)), false),
        (wrap(ALG, &[key, &[0]].concat()), false),
        (wrap(ALG, &key[1..]), false),
    ] {
        let mut cert = Certificate::parse(leaf).unwrap();
        cert.spki = &spki;
        let old = verify_tls13_signature_with_raw_key(msg, &spki.as_slice().into(), &proof, &algs);
        assert_eq!(old.is_ok(), expected, "key {spki:?}");
        assert_eq!(cert.ed25519(msg, sig).is_ok(), expected);
    }
}

// X.509 and TLS 1.2 allow all nine combinations. TLS 1.3
// constrains the curve even when the signature itself is valid.
fn matrix() {
    use SignatureScheme::*;
    let schemes = [
        ECDSA_NISTP256_SHA256,
        ECDSA_NISTP384_SHA384,
        ECDSA_NISTP521_SHA512,
    ];
    let algs = default_provider().signature_verification_algorithms;
    let now = UnixTime::now();
    for (dir, curve) in ["p256", "p384", "."].into_iter().zip(schemes) {
        let read = |name: &str| fs::read(std::path::Path::new(dir).join(name)).unwrap();
        let ca = read("ca.der");
        let leaf = read("leaf.der");
        let der = CertificateDer::from(leaf.as_slice());
        let cert = Certificate::parse(&leaf).unwrap();
        let anchors = [x509::Anchor::from_der(&ca).unwrap()];
        let mut store = RootCertStore::empty();
        store.add(ca.as_slice().into()).unwrap();
        let verifier =
            WebPkiServerVerifier::builder_with_provider(store.into(), default_provider().into())
                .build()
                .unwrap();
        for (scheme, digest) in schemes.into_iter().zip(["sha256", "sha384", "sha512"]) {
            let path = read(&format!("{digest}.der"));
            verifier
                .verify_server_cert(
                    &path.as_slice().into(),
                    &[],
                    &"localhost".try_into().unwrap(),
                    &[],
                    now,
                )
                .unwrap();
            Certificate::parse(&path)
                .unwrap()
                .verify_server("localhost", now.as_secs(), &[], &anchors)
                .unwrap();
            let sig = read(&format!("{digest}.sig"));
            let proof = signed(scheme, &sig);
            if scheme == curve {
                let spki = cert.spki;
                let width = match dir {
                    "p256" => 32,
                    "p384" => 48,
                    _ => 66,
                };
                let start = if spki[1] == 129 { 3 } else { 2 };
                let alg = &spki[start..start + 2 + spki[start + 1] as usize];
                let key = &spki[spki.len() - 1 - 2 * width..];
                assert_eq!(key[0], 4);
                let parity = key[2 * width] & 1;
                for (prefix, expected) in
                    [(2 + parity, true), (3 - parity, false), (6 + parity, false)]
                {
                    let data = [
                        &[48, (alg.len() + width + 4) as u8][..],
                        alg,
                        &[3, (width + 2) as u8, 0, prefix],
                        &key[1..=width],
                    ]
                    .concat();
                    let old = verify_tls13_signature_with_raw_key(
                        &leaf,
                        &data.as_slice().into(),
                        &proof,
                        &algs,
                    );
                    assert_eq!(old.is_ok(), expected);
                    let mut compressed = Certificate::parse(&leaf).unwrap();
                    compressed.spki = &data;
                    assert_eq!(
                        compressed.ecdsa(scheme.into(), &leaf, &sig, true).is_ok(),
                        expected
                    );
                }
            }
            verify_tls12_signature(&leaf, &der, &proof, &algs).unwrap();
            cert.ecdsa(scheme.into(), &leaf, &sig, false).unwrap();
            assert_eq!(
                verify_tls13_signature(&leaf, &der, &proof, &algs).is_ok(),
                curve == scheme
            );
            assert_eq!(
                cert.ecdsa(scheme.into(), &leaf, &sig, true).is_ok(),
                curve == scheme
            );
        }
    }
    eprintln!("matched all nine curve/digest combinations for chains, TLS 1.2 and TLS 1.3");
}

fn ml_cases(leaf: &[u8], id: u16, msg: &[u8], sig: &[u8]) {
    let cert = Certificate::parse(leaf).unwrap();
    let der = CertificateDer::from(leaf);
    let algs = default_provider().signature_verification_algorithms;
    let wrap = |p: &[u8]| {
        let mut header = cert.spki[..22].to_vec();
        header[2..4].copy_from_slice(&((p.len() + 18) as u16).to_be_bytes());
        header[19..21].copy_from_slice(&((p.len() + 1) as u16).to_be_bytes());
        header.extend(p);
        header
    };
    let proof = signed(id.into(), sig);
    for (spki, expected) in [
        (wrap(cert.spki), true),
        (wrap(&[cert.spki, &[0]].concat()), true),
        (wrap(&wrap(cert.spki)), false),
        (wrap(&cert.spki[23..]), false),
        (wrap(&[&cert.spki[22..], &[0]].concat()), false),
    ] {
        let old = verify_tls13_signature_with_raw_key(msg, &spki.as_slice().into(), &proof, &algs);
        let mut candidate = Certificate::parse(leaf).unwrap();
        candidate.spki = &spki;
        assert_eq!(old.is_ok(), expected);
        assert_eq!(candidate.mldsa(id, msg, sig).is_ok(), expected);
    }
    let (omega, k, c) = match id {
        0x0904 => (80, 4, 32),
        0x0905 => (55, 6, 48),
        _ => (75, 8, 64),
    };
    let reject = |scheme: u16, data: &[u8]| {
        let proof = signed(scheme.into(), data);
        assert!(verify_tls13_signature(msg, &der, &proof, &algs).is_err());
        assert!(cert.mldsa(scheme, msg, data).is_err());
    };
    reject(if id == 0x0904 { 0x0905 } else { 0x0904 }, sig);
    reject(id, &sig[..sig.len() - 1]);
    reject(id, &[sig, &[0]].concat());
    let mut changed = sig.to_vec();
    changed[c..c + 3].fill(0);
    reject(id, &changed);
    let tail = sig.len() - omega - k;
    for (positions, ends) in [
        (&[0u8, 0][..], [2, 2]),
        (&[2, 1], [2, 2]),
        (&[0, 1], [2, 1]),
        (&[0, 0], [omega as u8 + 1, 0]),
        (&[1, 0], [0, 0]),
    ] {
        let mut bad = sig.to_vec();
        bad[tail..].fill(0);
        bad[tail..tail + 2].copy_from_slice(positions);
        bad[tail + omega..tail + omega + 2].copy_from_slice(&ends);
        reject(id, &bad);
    }
}
