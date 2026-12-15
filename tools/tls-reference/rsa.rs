//! Compare RSA certificate and handshake signatures with Rustls.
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
    crypto::{
        aws_lc_rs::default_provider, verify_tls12_signature, verify_tls13_signature,
        verify_tls13_signature_with_raw_key,
    },
    internal::msgs::codec::Codec,
    pki_types::{CertificateDer, PrivatePkcs8KeyDer},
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

// Exercise the pinned provider's alternate public-key decoder. The
// generated 2048-4096 bit keys use two-byte lengths for these fields.
fn check_key_formats(leaf: &[u8], msg: &[u8], dss: &DigitallySignedStruct) {
    fn der(tag: u8, parts: &[&[u8]]) -> Vec<u8> {
        let len: usize = parts.iter().map(|p| p.len()).sum();
        assert!((256..65535).contains(&len));
        let mut out = vec![tag, 130];
        out.extend((len as u16).to_be_bytes());
        for p in parts {
            out.extend_from_slice(p);
        }
        out
    }
    let spki = Certificate::parse(leaf).unwrap().spki;
    let alg = &spki[4..19];
    let absent = &[&[48, 11][..], &alg[2..13]].concat();
    let raw = &spki[24..];
    let wrap = |a: &[u8], k: &[u8]| der(48, &[a, &der(3, &[&[0], k])]);
    assert_eq!(wrap(alg, raw), spki);
    let algs = default_provider().signature_verification_algorithms;
    for (key, expected) in [
        (wrap(alg, spki), true),
        (wrap(alg, &wrap(absent, raw)), true),
        (wrap(alg, &[spki, &[0]].concat()), true),
        (wrap(absent, raw), false),
        (wrap(alg, &wrap(alg, spki)), false),
        (wrap(alg, &[raw, &[0]].concat()), false),
        (wrap(alg, &raw[..raw.len() - 1]), false),
    ] {
        let mut cert = Certificate::parse(leaf).unwrap();
        cert.spki = &key;
        let old = verify_tls13_signature_with_raw_key(msg, &key.as_slice().into(), dss, &algs);
        assert_eq!(old.is_ok(), expected);
        assert_eq!(
            cert.rsa(u16::from(dss.scheme), msg, dss.signature())
                .is_ok(),
            expected
        );
    }
}

fn run(bits: usize) {
    use SignatureScheme::*;
    let leaf = fs::read(format!("{bits}/leaf.der")).unwrap();
    let cert = Certificate::parse(&leaf).unwrap();
    cert.check_signature(&cert).unwrap();
    for digest in [256, 384, 512] {
        let mut data = fs::read(format!("{bits}/pss-sha{digest}.der")).unwrap();
        Certificate::parse(&data)
            .unwrap()
            .check_signature(&cert)
            .unwrap();
        *data.last_mut().unwrap() ^= 1;
        assert!(
            Certificate::parse(&data)
                .unwrap()
                .check_signature(&cert)
                .is_err()
        );
    }
    let der = CertificateDer::from(leaf.as_slice());
    let provider = default_provider();
    let algs = &provider.signature_verification_algorithms;
    let key = provider
        .key_provider
        .load_private_key(
            PrivatePkcs8KeyDer::from(fs::read(format!("{bits}/key.der")).unwrap()).into(),
        )
        .unwrap();
    for (scheme, digest) in [
        (RSA_PKCS1_SHA256, 256),
        (RSA_PKCS1_SHA384, 384),
        (RSA_PKCS1_SHA512, 512),
        (RSA_PSS_SHA256, 256),
        (RSA_PSS_SHA384, 384),
        (RSA_PSS_SHA512, 512),
    ] {
        let signer = key.choose_scheme(&[scheme]).unwrap();
        let raw = u16::from(scheme);
        let pss = raw >= 0x0804;
        let mode = if pss { "pss" } else { "pkcs1" };
        let label = format!("rsa{bits}_{mode}_{digest}");
        let mut samples = Vec::new();
        for i in 0..16 {
            let mut msg = vec![32u8; 64];
            msg.extend_from_slice(b"TLS 1.3, server CertificateVerify\0");
            let hash = vec![i; if i % 2 == 0 { 32 } else { 48 }];
            msg.extend_from_slice(&hash);
            let sig = signer.sign(&msg).unwrap();
            let dss = signed(scheme, &sig);
            if i == 0 && scheme == RSA_PSS_SHA256 {
                check_key_formats(&leaf, &msg, &dss);
            }
            verify_tls12_signature(&msg, &der, &dss, algs).unwrap();
            cert.rsa(raw, &msg, &sig).unwrap();
            assert_eq!(verify_tls13_signature(&msg, &der, &dss, algs).is_ok(), pss);
            let wire = dss.get_encoding();
            assert_eq!(cert.server_verify(&hash, &wire).is_ok(), pss);
            assert!(cert.server_verify(&hash, &wire[0..wire.len() - 1]).is_err());
            let mut bad = sig.clone();
            bad[i as usize] ^= 1;
            for (m, s) in [
                (&msg[..], &bad[..]),
                (&msg[..], &sig[1..]),
                (&msg[1..], &sig[..]),
            ] {
                assert!(verify_tls12_signature(m, &der, &signed(scheme, s), algs).is_err());
                assert!(cert.rsa(raw, m, s).is_err());
            }
            samples.push((msg, sig, dss));
        }
        #[cfg(any(windows, all(target_arch = "x86_64", target_os = "linux")))]
        if std::env::args().nth(1).is_some() && (bits == 2048 || scheme == RSA_PSS_SHA256) {
            let (mut i, mut j) = (0, 0);
            let reference = if pss {
                verify_tls13_signature
            } else {
                verify_tls12_signature
            };
            counter::compare(
                &label,
                32,
                || {
                    let (m, _, dss) = &samples[i % 16];
                    i += 1;
                    black_box(
                        reference(black_box(m), black_box(&der), black_box(dss), algs).unwrap(),
                    );
                },
                || {
                    let (m, sig, _) = &samples[j % 16];
                    j += 1;
                    Certificate::parse(black_box(&leaf))
                        .unwrap()
                        .rsa(raw, black_box(m), black_box(sig))
                        .unwrap();
                },
            );
        }
    }
    eprintln!("{bits} matched RSA signatures and rejections");
}
fn main() {
    if std::env::var_os("REQUIRE_TLS_CANDIDATE").is_some() {
        std::process::exit(2);
    }
    eprintln!("reference=rustls candidate=rsa-only");
    for bits in [2048, 3072, 4096] {
        run(bits);
    }
}
