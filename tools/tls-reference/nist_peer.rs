//! Differential checks for uncompressed NIST key shares.
use super::{Exchange, GROUP, LABEL, PRIME, ZERO_Y};
pub(super) fn check() {
    for _ in 0..128 {
        let a = GROUP.start().unwrap();
        let b = Exchange::start().unwrap();
        let public = *b.public();
        let shared = b.complete(a.pub_key()).unwrap();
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
    let valid = *Exchange::start().unwrap().public();
    let split = valid.len().div_ceil(2);
    for n in 0..valid.len() {
        compare(&valid[..n]);
    }
    compare(&[valid.as_slice(), &[0]].concat());
    for tag in 0..=255 {
        let mut b = valid;
        b[0] = tag;
        compare(&b);
        if tag == 2 || tag == 3 {
            compare(&b[..split]);
        }
    }
    for i in 1..valid.len() {
        for bit in [1, 128] {
            let mut b = valid;
            b[i] ^= bit;
            compare(&b);
        }
    }
    for val in [0, 255] {
        let mut b = valid;
        b[1..split].fill(val);
        compare(&b);
        b = valid;
        b[split..].fill(val);
        compare(&b);
    }
    let mut point = valid;
    point[1..split].fill(0);
    decode(&mut point[split..], ZERO_Y);
    compare(&point);
    decode(&mut point[1..split], PRIME);
    compare(&point);
    eprintln!("{LABEL} cross-agreements and key acceptance passed");
}

fn decode(dst: &mut [u8], hex: &str) {
    assert_eq!(dst.len() * 2, hex.len());
    for (i, b) in dst.iter_mut().enumerate() {
        *b = u8::from_str_radix(&hex[2 * i..2 * i + 2], 16).unwrap();
    }
}
