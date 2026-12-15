//! Offline X25519 comparison. Each key is consumed by at most one agreement.
#[cfg(feature = "allocations")]
#[path = "../serial-reference/allocations.rs"]
mod counter;
#[cfg(all(
    not(feature = "allocations"),
    any(windows, all(target_arch = "x86_64", target_os = "linux"))
))]
#[path = "../serial-reference/cycles.rs"]
mod counter;

mod exchange_peer;
mod memory;
use rustls::crypto::aws_lc_rs::kx_group::X25519 as GROUP;
const LABEL: &str = "x25519";
#[cfg(any(windows, all(target_arch = "x86_64", target_os = "linux")))]
use std::hint::black_box;

#[path = "../../crates/deadlib-net/src/tls/x25519/mod.rs"]
mod x25519;
use x25519::Exchange;

fn check() {
    for i in 0..128 {
        let a = GROUP.start().unwrap();
        let b = Exchange::start().unwrap();
        let mut public = *b.public();
        let mut server: [u8; 32] = a.pub_key().try_into().unwrap();
        if i & 1 != 0 {
            public[31] |= 128;
        }
        if i & 2 != 0 {
            server[31] |= 128;
        }
        let shared = b.complete(&server).unwrap();
        assert_eq!(a.complete(&public).unwrap().secret_bytes(), shared.bytes());
    }
    let compare = |peer: &[u8]| {
        let reference = GROUP.start().unwrap().complete(peer);
        let ours = Exchange::start().unwrap().complete(peer);
        assert_eq!(reference.is_ok(), ours.is_ok(), "peer {peer:02x?}");
        if let Err(e) = reference {
            assert!(matches!(
                e,
                rustls::Error::PeerMisbehaved(rustls::PeerMisbehaved::InvalidKeyShare)
            ));
        }
    };
    for n in [0, 1, 2, 16, 30, 31, 33, 34, 64, 255] {
        compare(&[9; 255][..n]);
    }
    for encoded in [
        "e0eb7a7c3b41b8ae1656e3faf19fc46ada098deb9c32b1fd866205165f49b800",
        "5f9c95bca3508c24b1d0b1559c83ef5b04445cc4581c8e86d8224eddd09f1157",
    ] {
        let mut u: [u8; 32] =
            std::array::from_fn(|i| u8::from_str_radix(&encoded[2 * i..2 * i + 2], 16).unwrap());
        compare(&u);
        u[31] |= 128;
        compare(&u);
    }
    for i in 0..=19 {
        let mut small = [0u8; 32];
        small[0] = i;
        let mut near_p = [255u8; 32];
        near_p[0] = 236 + i;
        near_p[31] = 127;
        for mut u in [small, near_p] {
            compare(&u);
            u[31] |= 128;
            compare(&u);
        }
    }
    eprintln!("X25519 cross-agreements and key acceptance passed");
}

fn main() {
    if std::env::var_os("REQUIRE_TLS_CANDIDATE").is_some() {
        std::process::exit(2);
    }
    eprintln!("reference=rustls candidate=x25519-only");
    check();
    exchange_peer::run();
    #[cfg(any(windows, all(target_arch = "x86_64", target_os = "linux")))]
    if let Some(n) = std::env::args().nth(1) {
        exchange_peer::measure(n.parse().unwrap());
    }
}
