//! Test-only Rustls adapter. The peer always uses the locked AWS-LC provider.
#[cfg(feature = "allocations")]
#[path = "../serial-reference/allocations.rs"]
mod counter;
#[cfg(all(
    not(feature = "allocations"),
    any(windows, all(target_arch = "x86_64", target_os = "linux"))
))]
#[path = "../serial-reference/cycles.rs"]
mod counter;
mod kx_handshake;
mod memory;
#[path = "../../crates/deadlib-net/src/tls/mlkem768/mod.rs"]
mod mlkem768;
#[path = "../../crates/deadlib-net/src/tls/x25519/mod.rs"]
mod x25519;
use mlkem768::{Exchange, Hybrid};
use rustls::{
    Error, NamedGroup, PeerMisbehaved, ProtocolVersion,
    crypto::{
        ActiveKeyExchange, SharedSecret, SupportedKxGroup,
        aws_lc_rs::kx_group::{MLKEM768, X25519, X25519MLKEM768},
    },
    version::{TLS12, TLS13},
};
const INVALID: Error = Error::PeerMisbehaved(PeerMisbehaved::InvalidKeyShare);

#[derive(Debug)]
struct Local(bool);
static PURE: Local = Local(false);
static BOTH: Local = Local(true);
impl SupportedKxGroup for Local {
    fn start(&self) -> Result<Box<dyn ActiveKeyExchange>, Error> {
        if self.0 {
            Ok(Box::new(
                Hybrid::start().map_err(|_| Error::FailedToGetRandomBytes)?,
            ))
        } else {
            Ok(Box::new(
                Exchange::start().map_err(|_| Error::FailedToGetRandomBytes)?,
            ))
        }
    }
    fn name(&self) -> NamedGroup {
        if self.0 {
            X25519MLKEM768.name()
        } else {
            MLKEM768.name()
        }
    }
    fn usable_for_version(&self, v: ProtocolVersion) -> bool {
        v == ProtocolVersion::TLSv1_3
    }
}
impl ActiveKeyExchange for Exchange {
    fn group(&self) -> NamedGroup {
        PURE.name()
    }
    fn pub_key(&self) -> &[u8] {
        self.public()
    }
    fn complete(self: Box<Self>, peer: &[u8]) -> Result<SharedSecret, Error> {
        let k = (*self).complete(peer).map_err(|_| INVALID)?;
        Ok(SharedSecret::from(k.bytes().as_slice()))
    }
}
impl ActiveKeyExchange for Hybrid {
    fn group(&self) -> NamedGroup {
        BOTH.name()
    }
    fn pub_key(&self) -> &[u8] {
        self.public()
    }
    fn complete(self: Box<Self>, peer: &[u8]) -> Result<SharedSecret, Error> {
        let k = (*self).complete(peer).map_err(|_| INVALID)?;
        Ok(SharedSecret::from(k.bytes().as_slice()))
    }
    fn hybrid_component(&self) -> Option<(NamedGroup, &[u8])> {
        Some((NamedGroup::X25519, self.component()))
    }
    fn complete_hybrid_component(self: Box<Self>, peer: &[u8]) -> Result<SharedSecret, Error> {
        let k = (*self).complete_component(peer).map_err(|_| INVALID)?;
        Ok(SharedSecret::from(k.bytes().as_slice()))
    }
}

type Group = &'static dyn SupportedKxGroup;
fn check(reference: Group, local: Group, hybrid: bool) {
    for v in [ProtocolVersion::TLSv1_2, ProtocolVersion::TLSv1_3] {
        assert_eq!(local.usable_for_version(v), reference.usable_for_version(v));
    }
    let size = if hybrid { 1120 } else { 1088 };
    for i in 0..64 {
        let k = local.start().unwrap();
        assert_eq!(k.pub_key().len(), size + 96);
        if hybrid {
            assert_eq!(
                k.hybrid_component(),
                Some((NamedGroup::X25519, &k.pub_key()[1184..]))
            );
        }
        let mut response = reference.start_and_complete(k.pub_key()).unwrap();
        assert_eq!(response.pub_key.len(), size);
        if i >= 32 {
            response.pub_key[(i - 32) * 34] ^= 1;
        }
        let shared = k.complete(&response.pub_key).unwrap();
        assert_eq!(shared.secret_bytes().len(), if hybrid { 64 } else { 32 });
        assert_eq!(
            shared.secret_bytes() == response.secret.secret_bytes(),
            i < 32
        );
        if hybrid {
            assert_eq!(
                &shared.secret_bytes()[32..],
                &response.secret.secret_bytes()[32..]
            );
        }
    }
    for n in [
        0, 1, 32, 1087, 1088, 1089, 1119, 1120, 1121, 1184, 1216, 2048,
    ] {
        for byte in [0, 9, 255] {
            let peer = vec![byte; n];
            for group in [reference, local] {
                let result = group.start().unwrap().complete(&peer);
                if n == size && (!hybrid || byte != 0) {
                    assert!(result.is_ok());
                } else {
                    assert!(matches!(
                        result,
                        Err(Error::PeerMisbehaved(PeerMisbehaved::InvalidKeyShare))
                    ));
                }
            }
        }
    }
    eprintln!(
        "{:?} cross-agreements, implicit rejection and length checks passed",
        reference.name()
    );
}

#[cfg(any(windows, all(target_arch = "x86_64", target_os = "linux")))]
fn measure(pairs: usize) {
    use std::hint::black_box;
    // A valid ciphertext is bound to the exact client public key.
    // Time the full round trip with the same server on both sides,
    // and separately time completion with prepared one-use pairs.
    macro_rules! bench {
        ($name:literal,$group:ident,$ty:ident) => {{
            counter::compare(
                concat!($name, "_start"),
                64,
                || {
                    let k = $group.start().unwrap();
                    black_box(k.pub_key());
                },
                || {
                    let k = $ty::start().unwrap();
                    black_box(k.public());
                },
            );
            counter::compare(
                concat!($name, "_roundtrip"),
                32,
                || {
                    let k = $group.start().unwrap();
                    let reply = $group.start_and_complete(k.pub_key()).unwrap();
                    black_box(k.complete(&reply.pub_key).unwrap().secret_bytes());
                },
                || {
                    let k = $ty::start().unwrap();
                    let reply = $group.start_and_complete(k.public()).unwrap();
                    black_box(k.complete(&reply.pub_key).unwrap().bytes());
                },
            );
            let count = if cfg!(feature = "allocations") {
                35
            } else {
                (pairs + 1) * 32
            };
            let mut old: Vec<_> = (0..count)
                .map(|_| {
                    let k = $group.start().unwrap();
                    let reply = $group.start_and_complete(k.pub_key()).unwrap();
                    (k, reply.pub_key)
                })
                .collect();
            let mut new: Vec<_> = (0..count)
                .map(|_| {
                    let k = $ty::start().unwrap();
                    let reply = $group.start_and_complete(k.public()).unwrap();
                    (k, reply.pub_key)
                })
                .collect();
            counter::compare(
                concat!($name, "_agree"),
                32,
                || {
                    let (k, c) = old.pop().unwrap();
                    black_box(k.complete(&c).unwrap().secret_bytes());
                },
                || {
                    let (k, c) = new.pop().unwrap();
                    black_box(k.complete(&c).unwrap().bytes());
                },
            );
            assert!(old.is_empty() && new.is_empty());
        }};
    }
    bench!("mlkem768", MLKEM768, Exchange);
    bench!("hybrid", X25519MLKEM768, Hybrid);
}

fn main() {
    if std::env::var_os("REQUIRE_TLS_CANDIDATE").is_some() {
        std::process::exit(2);
    }
    eprintln!("reference=rustls candidate=mlkem768-and-hybrid-only");
    check(MLKEM768, &PURE, false);
    check(X25519MLKEM768, &BOTH, true);
    let versions = [&TLS13, &TLS12];
    let refs = [X25519MLKEM768, X25519];
    let ours: [Group; 2] = [&BOTH, X25519];
    kx_handshake::run(
        "mlkem768",
        &[&TLS13],
        &TLS13,
        &[MLKEM768],
        &[&PURE],
        &[MLKEM768],
        PURE.name(),
        true,
    );
    kx_handshake::run(
        "hybrid",
        &versions,
        &TLS13,
        &refs,
        &ours,
        &[],
        BOTH.name(),
        true,
    );
    for v in versions {
        kx_handshake::run(
            "fallback",
            &versions,
            v,
            &refs,
            &ours,
            &[X25519],
            NamedGroup::X25519,
            false,
        );
    }
    #[cfg(any(windows, all(target_arch = "x86_64", target_os = "linux")))]
    if let Some(n) = std::env::args().nth(1) {
        measure(n.parse().unwrap());
    }
}
