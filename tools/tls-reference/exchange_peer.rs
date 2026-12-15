//! The test adapter replaces only the client's key exchange. Rustls
//! owns handshake framing, peer authentication, key derivation and records.
use super::{Exchange, GROUP, LABEL};
#[cfg(any(windows, all(target_arch = "x86_64", target_os = "linux")))]
use super::{black_box, counter};
use rustls::{
    Error, NamedGroup, PeerMisbehaved,
    crypto::{ActiveKeyExchange, SharedSecret, SupportedKxGroup},
};

#[derive(Debug)]
struct Local;
impl SupportedKxGroup for Local {
    fn start(&self) -> Result<Box<dyn ActiveKeyExchange>, Error> {
        let k = Exchange::start().map_err(|_| Error::FailedToGetRandomBytes)?;
        Ok(Box::new(k))
    }
    fn name(&self) -> NamedGroup {
        GROUP.name()
    }
}
impl ActiveKeyExchange for Exchange {
    fn pub_key(&self) -> &[u8] {
        self.public()
    }
    fn group(&self) -> NamedGroup {
        GROUP.name()
    }
    fn complete(self: Box<Self>, peer: &[u8]) -> Result<SharedSecret, Error> {
        let shared = (*self)
            .complete(peer)
            .map_err(|_| Error::PeerMisbehaved(PeerMisbehaved::InvalidKeyShare))?;
        Ok(SharedSecret::from(shared.bytes().as_slice()))
    }
}

#[path = "kx_handshake.rs"]
mod kx_handshake;
pub(super) fn run() {
    for v in [&rustls::version::TLS12, &rustls::version::TLS13] {
        kx_handshake::run(LABEL, &[v], v, &[GROUP], &[&Local], &[], GROUP.name(), true);
    }
}
#[cfg(any(windows, all(target_arch = "x86_64", target_os = "linux")))]
pub(super) fn measure(pairs: usize) {
    let wide = GROUP.name() == NamedGroup::secp384r1;
    let batch = if wide { 16 } else { 64 };
    let peer = GROUP.start().unwrap().pub_key().to_vec();
    counter::compare(
        &format!("{LABEL}_start"),
        if wide { 32 } else { 96 },
        || {
            let k = GROUP.start().unwrap();
            black_box(k.pub_key());
        },
        || {
            let k = Exchange::start().unwrap();
            black_box(k.public());
        },
    );
    counter::compare(
        &format!("{LABEL}_full"),
        batch,
        || {
            let k = GROUP.start().unwrap();
            black_box(k.pub_key());
            black_box(k.complete(black_box(&peer)).unwrap().secret_bytes());
        },
        || {
            let k = Exchange::start().unwrap();
            black_box(k.public());
            black_box(k.complete(black_box(&peer)).unwrap().bytes());
        },
    );
    // Prepare distinct, single-use keys outside the counters. The cycle
    // helper warms a full batch. The allocator helper warms three inputs.
    let count = if cfg!(feature = "allocations") {
        batch + 3
    } else {
        (pairs + 1) * batch
    };
    let mut old: Vec<_> = (0..count).map(|_| GROUP.start().unwrap()).collect();
    let mut new: Vec<_> = (0..count).map(|_| Exchange::start().unwrap()).collect();
    counter::compare(
        &format!("{LABEL}_agree"),
        batch,
        || {
            black_box(
                old.pop()
                    .unwrap()
                    .complete(black_box(&peer))
                    .unwrap()
                    .secret_bytes(),
            );
        },
        || {
            black_box(
                new.pop()
                    .unwrap()
                    .complete(black_box(&peer))
                    .unwrap()
                    .bytes(),
            );
        },
    );
    assert!(old.is_empty() && new.is_empty());
}
