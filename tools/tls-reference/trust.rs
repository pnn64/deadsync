//! Differential server authentication with temporary CAs and the pinned roots.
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

#[allow(dead_code)]
mod roots;

use rustls::{
    client::{WebPkiServerVerifier, danger::ServerCertVerifier},
    crypto::aws_lc_rs::default_provider,
    pki_types::{CertificateDer, ServerName, UnixTime},
};
use std::{fs, hint::black_box, time::Duration};
use x509::{Anchor, Certificate};

fn read(name: &str) -> Vec<u8> {
    fs::read(format!("{name}.der")).unwrap()
}

fn main() {
    if std::env::var_os("REQUIRE_TLS_CANDIDATE").is_some() {
        std::process::exit(2);
    }
    eprintln!("reference=rustls candidate=certificate-trust-only");
    let now = UnixTime::now().as_secs();
    let mut count = 0;
    for root in ["root", "ec", "limited", "critical"] {
        let ca = read(root);
        let mut anchors = x509::ROOTS.to_vec();
        anchors.push(Anchor::from_der(&ca).unwrap());
        // The native connector retains only the parsed trust fields.
        let custom = [x509::OwnedAnchor::from_der(&ca).unwrap()];
        let trust = x509::Trust {
            anchors: x509::ROOTS,
            custom: &custom,
        };
        let mut store = roots::store();
        store.add(ca.as_slice().into()).unwrap();
        let verifier =
            WebPkiServerVerifier::builder_with_provider(store.into(), default_provider().into())
                .build()
                .unwrap();

        let mut check =
            |label: &str, leaf: &str, extra: &[&str], host: &str, time: u64, accept: bool| {
                let mut data = read(leaf);
                if label == "bad_signature" {
                    *data.last_mut().unwrap() ^= 1;
                }
                let end = CertificateDer::from(data.as_slice());
                let bytes: Vec<_> = extra.iter().map(|name| read(name)).collect();
                let refs: Vec<_> = bytes.iter().map(Vec::as_slice).collect();
                let chain: Vec<_> = refs.iter().map(|&b| CertificateDer::from(b)).collect();
                let server = ServerName::try_from(host).unwrap();
                let date = UnixTime::since_unix_epoch(Duration::from_secs(time));
                let old = || {
                    verifier.verify_server_cert(
                        black_box(&end),
                        black_box(&chain),
                        black_box(&server),
                        &[],
                        black_box(date),
                    )
                };
                let new = || {
                    Certificate::parse(black_box(&data)).and_then(|cert| {
                        cert.verify_server(
                            black_box(host),
                            black_box(time),
                            black_box(&refs),
                            black_box(&anchors),
                        )
                    })
                };
                let a = old();
                let b = new();
                let owned = Certificate::parse(&data)
                    .and_then(|cert| cert.verify_with(host, time, &refs, trust));
                assert_eq!(owned, b, "owned root {root} {leaf} {host} {extra:?}");
                assert_eq!(a.is_ok(), accept, "{root} {leaf} {host} {extra:?} {a:?}");
                assert_eq!(b.is_ok(), accept, "{root} {leaf} {host} {extra:?} {b:?}");
                count += 1;
                #[cfg(any(windows, all(target_arch = "x86_64", target_os = "linux")))]
                if !label.is_empty() && std::env::args().nth(1).is_some() {
                    let n = if matches!(label, "unknown" | "expired") {
                        1024
                    } else {
                        16
                    };
                    counter::compare(
                        label,
                        n,
                        || {
                            black_box(old().is_ok());
                        },
                        || {
                            black_box(new().is_ok());
                        },
                    );
                }
            };
        let host = "api.example.test";
        match root {
            "ec" => check("direct_ec", "via-ec", &[], host, now, true),
            "critical" => {
                check("", "via-root", &[], host, now, true);
                check("", "unknown-ext", &[], host, now, false);
                check("", "via-issuer", &["unknown-ca"], host, now, false);
            }
            "limited" => {
                check("", "other", &[], host, now, false);
                check("", "via-root", &[], host, now, true);
                check("", "outside", &["issuer"], host, now, false);
            }
            _ => {
                check("direct_rsa", "via-root", &[], host, now, true);
                check("constrained", "via-issuer", &["issuer"], host, now, true);
                check(
                    "alternate",
                    "via-issuer",
                    &["wrong", "issuer"],
                    host,
                    now,
                    true,
                );
                check("wrong_name", "via-root", &[], "cn.example.test", now, false);
                check("expired", "via-root", &[], host, now + 3 * 86400, false);
                check("unknown", "via-issuer", &[], host, now, false);
                check("bad_signature", "via-root", &[], host, now, false);
                check("excluded", "excluded", &["issuer"], host, now, false);
                check("", "via-root", &[], host, 0, false);
                check("", "via-ec", &["ec"], host, now, false);
                check("", "via-issuer", &["notca"], host, now, false);
                check("", "via-issuer", &["clientca"], host, now, false);
                check("", "via-issuer", &["issuer", "issuer"], host, now, true);
                check("", "via-child", &["issuer", "child"], host, now, false);
                check("", "common", &[], "cn.example.test", now, false);
                check("", "client", &[], host, now, false);
                check("", "root", &[], host, now, false);
                check("", "wild", &["issuer"], host, now, false);
                for name in ["outside", "network"] {
                    check("", name, &["issuer"], host, now, false);
                }
                for name in [
                    "API.EXAMPLE.TEST.",
                    "a.svc.example.test",
                    "127.0.0.1",
                    "::1",
                    "0:0:0:0:0:0:0:1",
                ] {
                    check("", "via-issuer", &["issuer"], name, now, true);
                }
                for name in [
                    "svc.example.test",
                    "a.b.svc.example.test",
                    "127.0.0.2",
                    "::ffff:127.0.0.1",
                    "cn.example.test",
                ] {
                    check("", "via-issuer", &["issuer"], name, now, false);
                }
            }
        }
    }
    eprintln!("{count} server certificate outcomes matched");
}
