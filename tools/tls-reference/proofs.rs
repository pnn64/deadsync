//! Exercise server proof and certificate errors on an in-memory Rustls peer.
use super::*;
use rustls::{
    SignatureAlgorithm, SignatureScheme,
    sign::{Signer, SigningKey},
};
use std::fs::read;

#[derive(Clone, Copy, Debug)]
pub(super) enum Proof {
    Valid,
    Changed,
    Short,
    Empty,
    Scheme(u16),
}

#[derive(Debug)]
struct Key(Arc<dyn SigningKey>, Proof);
#[derive(Debug)]
struct Signature(Box<dyn Signer>, Proof);

impl SigningKey for Key {
    fn choose_scheme(&self, offered: &[SignatureScheme]) -> Option<Box<dyn Signer>> {
        Some(Box::new(Signature(self.0.choose_scheme(offered)?, self.1)))
    }
    fn algorithm(&self) -> SignatureAlgorithm {
        self.0.algorithm()
    }
}
impl Signer for Signature {
    fn scheme(&self) -> SignatureScheme {
        if let Proof::Scheme(id) = self.1 {
            SignatureScheme::from(id)
        } else {
            self.0.scheme()
        }
    }
    fn sign(&self, message: &[u8]) -> Result<Vec<u8>, rustls::Error> {
        let mut bytes = self.0.sign(message)?;
        match self.1 {
            Proof::Valid => (),
            Proof::Changed | Proof::Scheme(_) => *bytes.last_mut().unwrap() ^= 1,
            Proof::Short => bytes.truncate(1),
            Proof::Empty => bytes.clear(),
        }
        Ok(bytes)
    }
}

pub(super) fn peer(
    base: &Arc<ServerConfig>,
    proof: Proof,
    chain: Vec<Vec<u8>>,
) -> Arc<ServerConfig> {
    certificates::signed_peer(base, chain, |key| Arc::new(Key(key, proof)))
}

pub(super) fn check(ca: &'static [u8]) {
    let old = Reference::new(Some(ca), false);
    let new = Candidate::new(Some(ca), false);
    let mut count = 0;
    for version in [&version::TLS12, &version::TLS13] {
        let base = server(version);
        let mut compare = |case: &str, cfg: Arc<ServerConfig>| {
            for limit in [16384, 7] {
                let a = auth::observe(&old, &cfg, limit);
                let b = auth::observe(&new, &cfg, limit);
                assert_eq!(
                    a.succeeded(),
                    matches!(case, "Valid" | "chain-Valid"),
                    "{case} {a:?}"
                );
                assert_eq!(a, b, "{:?} {case} limit {limit}", version.version);
                count += 1;
            }
        };
        for proof in [Proof::Valid, Proof::Changed, Proof::Short, Proof::Empty] {
            compare(
                &format!("{proof:?}"),
                peer(&base, proof, vec![read("leaf.der").unwrap()]),
            );
            compare(
                &format!("chain-{proof:?}"),
                peer(&base, proof, certificates::chain()),
            );
        }
        for case in [
            "reversed",
            "mismatch",
            "version",
            "broken",
            "badtime",
            "unused",
            "duplicate",
        ] {
            compare(
                case,
                certificates::peer(&base, vec![read(format!("{case}.der")).unwrap()]),
            );
            compare(
                &format!("{case}-ca"),
                certificates::peer(
                    &base,
                    vec![
                        read("chained.der").unwrap(),
                        read(format!("{case}-ca.der")).unwrap(),
                    ],
                ),
            );
        }
    }
    assert_eq!(count, 88);
    eprintln!("{count} proof checks passed");
}

pub(super) fn schemes(ca: &'static [u8]) {
    let old = Reference::new(Some(ca), false);
    let new = Candidate::new(Some(ca), false);
    let mut count = 0;
    for version in [&version::TLS12, &version::TLS13] {
        let base = server(version);
        let mut compare = |case: &str, cfg: &Arc<ServerConfig>| {
            for limit in [16384, 7] {
                let a = auth::observe(&old, cfg, limit);
                let b = auth::observe(&new, cfg, limit);
                assert!(!a.succeeded(), "{case}");
                assert_eq!(a, b, "{:?} {case} limit {limit}", version.version);
                count += 1;
            }
        };
        for id in [
            0x0000, 0x0201, 0x0203, 0x0301, 0x0401, 0x0808, 0x0809, 0xfefe,
        ] {
            let cfg = peer(&base, Proof::Scheme(id), vec![read("leaf.der").unwrap()]);
            compare(&format!("{id:04x}"), &cfg);
        }
        let (kind, target) = if version.version == rustls::ProtocolVersion::TLSv1_2 {
            (12, base)
        } else {
            (15, flight::encrypted_peer())
        };
        for data in [
            &[][..],
            &[4],
            &[4, 3],
            &[4, 3, 0],
            &[4, 3, 0, 2, 1],
            &[4, 3, 0, 0, 1],
            &[255, 255, 255, 255],
            &[255, 255, 0, 0, 0],
            &[4, 3, 0, 0],
            &[5, 3, 0, 0],
            &[6, 3, 0, 0],
            &[8, 7, 0, 0],
            &[8, 4, 0, 0],
            &[8, 5, 0, 0],
            &[8, 6, 0, 0],
            &[9, 4, 0, 0],
            &[9, 5, 0, 0],
            &[9, 6, 0, 0],
        ] {
            flight::with_body(kind, data, || compare(&format!("{data:02x?}"), &target));
        }
    }
    assert_eq!(count, 104);
    eprintln!("{count} scheme checks passed");
}
