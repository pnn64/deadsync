//! Independent reference for the pinned Mozilla anchors. Run snapshot.py first.
#[path = "../../crates/deadlib-net/src/http/roots.rs"]
mod roots;

#[cfg(feature = "allocations")]
#[path = "../serial-reference/allocations.rs"]
mod measure;
#[cfg(not(feature = "allocations"))]
#[path = "../serial-reference/cycles.rs"]
mod measure;

use rustls::{
    ClientConfig, RootCertStore,
    client::{WebPkiServerVerifier, danger::ServerCertVerifier},
    pki_types::{CertificateDer, ServerName, UnixTime},
};
use std::{hint::black_box, sync::Arc, time::Duration};

fn baseline() -> RootCertStore {
    RootCertStore {
        roots: webpki_roots::TLS_SERVER_ROOTS.to_vec(),
    }
}

// Use the application's exact builder, including its provider selection.
#[allow(deprecated)]
fn config(store: RootCertStore) -> Arc<ClientConfig> {
    Arc::new(
        ClientConfig::builder()
            .with_root_certificates(store)
            .with_no_client_auth(),
    )
}

fn verifier(store: RootCertStore) -> Arc<WebPkiServerVerifier> {
    WebPkiServerVerifier::builder_with_provider(
        Arc::new(store),
        Arc::new(rustls::crypto::aws_lc_rs::default_provider()),
    )
    .build()
    .unwrap()
}

fn main() {
    let old = baseline();
    let new = roots::store();
    assert_eq!(old.roots.len(), new.roots.len());
    for (index, (a, b)) in old.roots.iter().zip(&new.roots).enumerate() {
        assert_eq!(a.subject, b.subject, "subject {index}");
        assert_eq!(
            a.subject_public_key_info, b.subject_public_key_info,
            "SPKI {index}"
        );
        assert_eq!(
            a.name_constraints, b.name_constraints,
            "constraints {index}"
        );
    }
    let old = verifier(old);
    let new = verifier(new);
    let der = |file: &str| {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/roots-check");
        CertificateDer::from(std::fs::read(dir.join(file)).expect("run snapshot.py first"))
    };
    let leaf = der("subj.der");
    let chain = [der("inter.der"), der("root.der")];
    let name = ServerName::try_from("testssl.kamusm.gov.tr").unwrap();
    let other = ServerName::try_from("other.invalid").unwrap();
    let time = UnixTime::since_unix_epoch(Duration::from_secs(1_493_668_479));
    let late = UnixTime::since_unix_epoch(Duration::from_secs(2_000_000_000));
    let mut corrupted = leaf.to_vec();
    *corrupted.last_mut().unwrap() ^= 1;
    let corrupted = CertificateDer::from(corrupted);

    for (case, cert, intermediates, host, now, valid) in [
        ("valid", &leaf, &chain[..], &name, time, true),
        ("hostname", &leaf, &chain[..], &other, time, false),
        ("expired", &leaf, &chain[..], &name, late, false),
        ("missing issuer", &leaf, &[][..], &name, time, false),
        ("signature", &corrupted, &chain[..], &name, time, false),
    ] {
        let check = |v: &WebPkiServerVerifier| {
            v.verify_server_cert(cert, intermediates, host, &[], now)
                .map(|_| ())
        };
        let expected = check(&old);
        assert_eq!(expected.is_ok(), valid, "{case}: {expected:?}");
        assert_eq!(expected, check(&new), "{case}");
    }

    if std::env::args().len() == 1 {
        return;
    }
    measure::compare(
        "store",
        16384,
        || {
            black_box(baseline());
        },
        || {
            black_box(roots::store());
        },
    );
    measure::compare(
        "config",
        4096,
        || {
            black_box(config(baseline()));
        },
        || {
            black_box(config(roots::store()));
        },
    );
    let verify = |v: &WebPkiServerVerifier| {
        black_box(
            v.verify_server_cert(&leaf, &chain, &name, &[], time)
                .unwrap(),
        );
    };
    let control = verifier(baseline());
    measure::compare("verify_control", 16, || verify(&old), || verify(&control));
    measure::compare("verify", 16, || verify(&old), || verify(&new));
}
