//! Compare client diagnostics and the peer's decoded certificate alerts.
use super::*;
use rustls::{
    pki_types::{CertificateDer, PrivatePkcs8KeyDer},
    sign::{CertifiedKey, SingleCertAndKey},
};
use std::fs::read;

pub(super) fn peer(base: &Arc<ServerConfig>, chain: Vec<Vec<u8>>) -> Arc<ServerConfig> {
    signed_peer(base, chain, |key| key)
}

pub(super) fn signed_peer(
    base: &Arc<ServerConfig>,
    chain: Vec<Vec<u8>>,
    wrap: impl FnOnce(Arc<dyn rustls::sign::SigningKey>) -> Arc<dyn rustls::sign::SigningKey>,
) -> Arc<ServerConfig> {
    configured_peer(base, chain, wrap, None)
}

pub(super) fn status_peer(base: &Arc<ServerConfig>) -> Arc<ServerConfig> {
    configured_peer(
        base,
        vec![read("leaf.der").unwrap()],
        |key| key,
        Some(vec![0x30, 0]),
    )
}

fn configured_peer(
    base: &Arc<ServerConfig>,
    chain: Vec<Vec<u8>>,
    wrap: impl FnOnce(Arc<dyn rustls::sign::SigningKey>) -> Arc<dyn rustls::sign::SigningKey>,
    status: Option<Vec<u8>>,
) -> Arc<ServerConfig> {
    let mut cfg = (**base).clone();
    let key = cfg
        .crypto_provider()
        .key_provider
        .load_private_key(PrivatePkcs8KeyDer::from(read("key.der").unwrap()).into())
        .unwrap();
    let mut pair = CertifiedKey::new(
        chain.into_iter().map(CertificateDer::from).collect(),
        wrap(key),
    );
    pair.ocsp = status;
    cfg.cert_resolver = Arc::new(SingleCertAndKey::from(pair));
    Arc::new(cfg)
}

pub(super) fn chain() -> Vec<Vec<u8>> {
    vec![read("chained.der").unwrap(), read("issuer.der").unwrap()]
}

pub(super) fn policy_chain(case: &str) -> Vec<Vec<u8>> {
    let get = |name: &str| read(format!("{name}.der")).unwrap();
    match case {
        "pathlen" => vec![get("grandchild"), get("child"), get("issuer")],
        "alternate" => vec![get("chained"), get("clientca"), get("issuer")],
        "competing" => vec![get("chained"), get("excluded"), get("otherca")],
        "later" => vec![get("chained"), get("nonca"), get("clientca")],
        "clientca" | "otherca" | "criticalca" | "nonca" | "permitted" | "outside" | "excluded"
        | "network" => vec![get("chained"), get(case)],
        _ => vec![get(case)],
    }
}

fn policy(ca: &'static [u8]) {
    let old = Reference::new(Some(ca), false);
    let new = Candidate::new(Some(ca), false);
    let mut count = 0;
    for version in [&version::TLS12, &version::TLS13] {
        let base = server(version);
        for case in [
            "noeku",
            "mixed",
            "optional",
            "client",
            "any",
            "other",
            "repeat",
            "custom",
            "emptyeku",
            "critical",
            "clientca",
            "otherca",
            "criticalca",
            "nonca",
            "permitted",
            "outside",
            "excluded",
            "network",
            "pathlen",
            "alternate",
            "competing",
            "later",
        ] {
            let cfg = peer(&base, policy_chain(case));
            let accepted = matches!(
                case,
                "noeku" | "mixed" | "optional" | "permitted" | "alternate"
            );
            for limit in [16384, 7] {
                let a = auth::observe(&old, &cfg, limit);
                let b = auth::observe(&new, &cfg, limit);
                assert_eq!(a.succeeded(), accepted, "{case} {a:?}");
                assert_eq!(a, b, "{:?} {case} read limit {limit}", version.version);
                count += 1;
            }
        }
    }
    assert_eq!(count, 88);
    eprintln!("{count} policy checks passed");
}

pub(super) fn check(ca: &'static [u8]) {
    if std::path::Path::new("noeku.der").exists() {
        policy(ca);
    }
    let leaf = read("leaf.der").unwrap();
    let mut bad = leaf.clone();
    *bad.last_mut().unwrap() ^= 1;
    let mut count = 0;
    for version in [&version::TLS12, &version::TLS13] {
        let base = server(version);
        let mut cases = vec![
            ("valid", base.clone(), "localhost", true),
            ("wrong name", base.clone(), "wrong.test", true),
            ("wrong IP", base.clone(), "127.0.0.2", true),
            ("unknown", base.clone(), "localhost", false),
            (
                "signature",
                peer(&base, vec![bad.clone()]),
                "localhost",
                true,
            ),
            ("empty", peer(&base, vec![]), "localhost", true),
            ("empty entry", peer(&base, vec![vec![]]), "localhost", true),
            (
                "encoding",
                peer(&base, vec![vec![0x30, 0]]),
                "localhost",
                true,
            ),
            (
                "CA as leaf",
                peer(&base, vec![ca.to_vec()]),
                "localhost",
                true,
            ),
            (
                "untrusted root",
                peer(&base, vec![leaf.clone(), ca.to_vec()]),
                "localhost",
                false,
            ),
        ];
        if std::path::Path::new("chained.der").exists() {
            let mut large = vec![read("chained.der").unwrap()];
            large.extend(vec![ca.to_vec(); 10]);
            large.push(read("issuer.der").unwrap());
            cases.extend([
                ("issuer", peer(&base, chain()), "localhost", true),
                ("late issuer", peer(&base, large), "localhost", true),
                (
                    "no issuer",
                    peer(&base, vec![read("chained.der").unwrap()]),
                    "localhost",
                    true,
                ),
                (
                    "expired",
                    peer(&base, vec![read("expired.der").unwrap()]),
                    "localhost",
                    true,
                ),
                (
                    "future",
                    peer(&base, vec![read("future.der").unwrap()]),
                    "localhost",
                    true,
                ),
            ]);
        }
        for (case, cfg, host, trusted) in cases {
            let roots = trusted.then_some(ca);
            let old = Reference::new(roots, false);
            let new = Candidate::new(roots, false);
            for limit in [16384, 7] {
                // Both errors include the exact verification second. Repeat
                // a pair if the clock advanced between the two connections.
                for attempt in 0..3 {
                    let second = || {
                        std::time::SystemTime::now()
                            .duration_since(std::time::UNIX_EPOCH)
                            .unwrap()
                            .as_secs()
                    };
                    let start = second();
                    let a = auth::observe_host(&old, &cfg, limit, host);
                    let b = auth::observe_host(&new, &cfg, limit, host);
                    if matches!(case, "expired" | "future") && second() != start && attempt < 2 {
                        continue;
                    }
                    assert_eq!(a, b, "{:?} {case} read limit {limit}", version.version);
                    break;
                }
                count += 1;
            }
        }
    }
    eprintln!("{count} certificate checks passed");
}
