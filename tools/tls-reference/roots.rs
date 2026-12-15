//! Pinned Mozilla server trust anchors. Refresh with tools/roots-reference.
//! The data license ships in assets/licenses/webpki-roots-CDLA-Permissive-2.0.txt.
use rustls::{
    RootCertStore,
    pki_types::{Der, TrustAnchor},
};

struct Anchor {
    subject: &'static [u8],
    spki: &'static [u8],
    constraints: Option<&'static [u8]>,
}

static ANCHORS: &[Anchor] = include!("../../crates/deadlib-net/src/http/anchors.in");

pub(super) fn store() -> RootCertStore {
    store_with_capacity(0)
}

pub(super) fn store_with_capacity(extra: usize) -> RootCertStore {
    // All fields borrow static bytes. Build the final vector directly so
    // we never dispatch through the owned-buffer cases of Der::clone.
    let mut roots = Vec::with_capacity(ANCHORS.len() + extra);
    roots.extend(ANCHORS.iter().map(|anchor| TrustAnchor {
        subject: Der::from_slice(anchor.subject),
        subject_public_key_info: Der::from_slice(anchor.spki),
        name_constraints: anchor.constraints.map(Der::from_slice),
    }));
    RootCertStore { roots }
}

#[test]
fn pinned_trust_anchor_fingerprint() {
    use rustls::crypto::aws_lc_rs::cipher_suite::TLS13_AES_128_GCM_SHA256;

    // SHA-256 over the ordered fields of webpki-roots 1.0.12. Prefix each
    // field with its big-endian byte length. None is distinct from empty.
    let suite = TLS13_AES_128_GCM_SHA256.tls13().unwrap();
    let mut hash = suite.common.hash_provider.start();
    let store = store();
    assert_eq!(store.roots.len(), 112);
    for root in &store.roots {
        for field in [
            Some(&root.subject),
            Some(&root.subject_public_key_info),
            root.name_constraints.as_ref(),
        ] {
            match field {
                Some(bytes) => {
                    hash.update(&(bytes.len() as u32).to_be_bytes());
                    hash.update(bytes.as_ref());
                }
                None => hash.update(&u32::MAX.to_be_bytes()),
            }
        }
    }
    assert_eq!(
        hash.finish().as_ref(),
        &[
            0x39, 0x17, 0xe8, 0x88, 0xd6, 0xe6, 0xa3, 0xae, 0x6a, 0x2b, 0xd3, 0x4a, 0x38, 0x48,
            0x12, 0x67, 0x19, 0xf5, 0xae, 0x9c, 0xb1, 0x60, 0x9b, 0xfc, 0x0f, 0xf0, 0xcc, 0x62,
            0x4b, 0xc5, 0x78, 0x6f
        ]
    );
}
