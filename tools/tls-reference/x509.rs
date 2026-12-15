//! Compare certificate parsing and public signature verification with Rustls.
// Shared NIST arithmetic is specialized inside each curve module.
#![allow(clippy::duplicate_mod)]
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
    DigitallySignedStruct, SignatureScheme,
    crypto::{aws_lc_rs::default_provider, verify_tls12_signature, verify_tls13_signature},
    internal::msgs::codec::Codec,
    pki_types::{CertificateDer, PrivatePkcs8KeyDer},
    server::ParsedCertificate,
};
use std::{fs, hint::black_box};
use x509::Certificate;

fn check(data: &[u8]) {
    let der = CertificateDer::from(data);
    let old = ParsedCertificate::try_from(&der);
    let new = Certificate::parse(data);
    assert_eq!(
        old.is_ok(),
        new.is_ok(),
        "reference={:?} local={:?}",
        old.as_ref().err(),
        new.as_ref().err()
    );
    if let (Ok(old), Ok(new)) = (old, new) {
        assert_eq!(old.subject_public_key_info().as_ref(), new.spki);
    }
}

fn signed(scheme: SignatureScheme, sig: &[u8]) -> DigitallySignedStruct {
    let mut encoded = Vec::new();
    scheme.encode(&mut encoded);
    (sig.len() as u16).encode(&mut encoded);
    encoded.extend_from_slice(sig);
    DigitallySignedStruct::read_bytes(&encoded).unwrap()
}

fn run(name: &str, scheme: Option<SignatureScheme>) {
    let leaf = fs::read(format!("{name}/leaf.der")).unwrap();
    let ca = fs::read(format!("{name}/ca.der")).unwrap();
    check(&leaf);
    check(&ca);
    let der = CertificateDer::from(leaf.as_slice());
    let cert = Certificate::parse(&leaf).unwrap();
    let issuer = Certificate::parse(&ca).unwrap();
    assert_eq!(cert.issuer, issuer.subject);
    assert_eq!(cert.serial, [2]);
    assert!(!cert.validity.is_empty() && cert.extensions.names.is_some());
    cert.check_signature(&issuer).unwrap();
    issuer.check_signature(&issuer).unwrap();
    // The pinned verifier checks the signature over the exact DER TBS.
    let mut bad = leaf.clone();
    let index = bad.len() - 1;
    bad[index] ^= 1;
    assert!(
        Certificate::parse(&bad)
            .unwrap()
            .check_signature(&issuer)
            .is_err()
    );
    eprintln!("{name} matched {} leaf variants", leaf.len() * 3);
    for n in 0..leaf.len() {
        check(&leaf[..n]);
    }
    let mut changed = leaf.clone();
    for i in 0..leaf.len() {
        for mask in [1, 128] {
            changed[i] ^= mask;
            check(&changed);
            changed[i] ^= mask;
        }
    }
    let measure = std::env::args().nth(1).is_some();
    #[cfg(any(windows, all(target_arch = "x86_64", target_os = "linux")))]
    if measure {
        counter::compare(
            &format!("{name}_parse"),
            1024,
            || {
                black_box(ParsedCertificate::try_from(black_box(&der)).unwrap());
            },
            || {
                black_box(Certificate::parse(black_box(&leaf)).unwrap());
            },
        );
    }
    let Some(scheme) = scheme else {
        return;
    };
    let raw = u16::from(scheme);
    let provider = default_provider();
    let algs = &provider.signature_verification_algorithms;
    let key = provider
        .key_provider
        .load_private_key(
            PrivatePkcs8KeyDer::from(fs::read(format!("{name}/key.der")).unwrap()).into(),
        )
        .unwrap();
    let signer = key.choose_scheme(&[scheme]).unwrap();
    let mut msg = vec![32u8; 64];
    msg.extend_from_slice(b"TLS 1.3, server CertificateVerify\0");
    msg.extend([17; 48]);
    let other = if name == "p256" {
        SignatureScheme::ECDSA_NISTP384_SHA384
    } else {
        SignatureScheme::ECDSA_NISTP256_SHA256
    };
    let mut samples = Vec::new();
    for i in 0..64 {
        msg[100] = i;
        let sig = signer.sign(&msg).unwrap();
        let dss = signed(scheme, &sig);
        verify_tls13_signature(&msg, &der, &dss, algs).unwrap();
        cert.ecdsa(raw, &msg, &sig, true).unwrap();
        let wire = dss.get_encoding();
        cert.server_verify(&msg[msg.len() - 48..], &wire).unwrap();
        assert!(
            cert.server_verify(&msg[msg.len() - 48..], &wire[..wire.len() - 1])
                .is_err()
        );
        verify_tls12_signature(&msg, &der, &dss, algs).unwrap();
        cert.ecdsa(raw, &msg, &sig, false).unwrap();
        let mut bad = sig.clone();
        let index = i as usize % bad.len();
        bad[index] ^= 1;
        assert!(verify_tls13_signature(&msg, &der, &signed(scheme, &bad), algs).is_err());
        assert!(cert.ecdsa(raw, &msg, &bad, true).is_err());
        assert!(cert.ecdsa(u16::from(other), &msg, &sig, true).is_err());
        assert!(verify_tls13_signature(&msg, &der, &signed(other, &sig), algs).is_err());
        samples.push((msg.clone(), sig, dss));
    }
    eprintln!("{name} matched certificate parses, signatures and rejections");
    #[cfg(any(windows, all(target_arch = "x86_64", target_os = "linux")))]
    if measure {
        let (mut i, mut j) = (0, 0);
        counter::compare(
            &format!("{name}_verify"),
            if name == "p256" { 64 } else { 8 },
            || {
                let (m, _, dss) = &samples[i % 64];
                i += 1;
                black_box(
                    verify_tls13_signature(black_box(m), black_box(&der), black_box(dss), algs)
                        .unwrap(),
                );
            },
            || {
                let (m, sig, _) = &samples[j % 64];
                j += 1;
                Certificate::parse(black_box(&leaf))
                    .unwrap()
                    .ecdsa(raw, black_box(m), black_box(sig), true)
                    .unwrap();
            },
        );
    }
}
fn main() {
    if std::env::var_os("REQUIRE_TLS_CANDIDATE").is_some() {
        std::process::exit(2);
    }
    eprintln!("reference=rustls candidate=x509-ecdsa-only");
    run("p256", Some(SignatureScheme::ECDSA_NISTP256_SHA256));
    run("p384", Some(SignatureScheme::ECDSA_NISTP384_SHA384));
    run("rsa", None);
}
