//! TLS 1.3 EncryptedExtensions sent under the local peer's handshake keys.
use super::*;

fn field(data: &[u8]) -> Vec<u8> {
    let mut out = u16::try_from(data.len()).unwrap().to_be_bytes().to_vec();
    out.extend(data);
    out
}

fn ext(kind: u16, data: &[u8]) -> Vec<u8> {
    let mut out = kind.to_be_bytes().to_vec();
    out.extend(field(data));
    out
}

pub(super) fn cases() -> Vec<(&'static str, Vec<u8>)> {
    let mut cases = vec![
        ("missing", vec![]),
        ("short", vec![0]),
        ("overrun", vec![0, 1]),
        ("trailing", vec![0, 0, 1]),
        ("short_type", field(&[0])),
        ("short_length", field(&[0, 5, 0])),
        ("short_value", field(&[0, 0, 0, 1])),
    ];
    let mut add = |name, body: &[u8]| cases.push((name, field(body)));
    for (name, kind, value) in [
        ("sni_data", 0, &[1][..]),
        ("status_data", 5, &[0]),
        ("formats", 11, &[1, 0]),
        ("formats_missing", 11, &[]),
        ("formats_empty", 11, &[0]),
        ("formats_short", 11, &[2, 0]),
        ("formats_tail", 11, &[1, 0, 1]),
        ("alpn", 16, &[0, 3, 2, 104, 50]),
        ("alpn_missing", 16, &[]),
        ("alpn_empty", 16, &[0, 0]),
        ("alpn_short", 16, &[0, 2, 2, 104]),
        ("alpn_multiple", 16, &[0, 4, 1, 1, 1, 2]),
        ("alpn_tail", 16, &[0, 2, 1, 1, 1]),
        ("cert_type", 19, &[0]),
        ("cert_type_missing", 20, &[]),
        ("ems", 23, &[]),
        ("ems_data", 23, &[1]),
        ("ticket", 35, &[]),
        ("identity", 41, &[0, 0]),
        ("identity_missing", 41, &[]),
        ("identity_trailing", 41, &[0, 0, 1]),
        ("early", 42, &[]),
        ("early_data", 42, &[0]),
        ("version", 43, &[3, 4]),
        ("version_short", 43, &[3]),
        ("cookie", 44, &[]),
        ("key", 51, &[0, 29, 0, 1, 4]),
        ("key_missing", 51, &[]),
        ("key_empty", 51, &[0, 29, 0, 0]),
        ("key_short", 51, &[0, 29, 0, 2, 4]),
        ("hint", 58, &[1]),
        ("hint_missing", 58, &[]),
        ("unoffered", 0xfefe, &[]),
        ("reneg", 0xff01, &[0]),
        ("reneg_short", 0xff01, &[1]),
        ("ech", 0xfe0d, &[0, 0]),
        ("ech_missing", 0xfe0d, &[]),
        ("ech_short", 0xfe0d, &[0, 1, 0]),
        ("ech_trailing", 0xfe0d, &[0, 0, 1]),
    ] {
        add(name, &ext(kind, value));
    }
    let valid = &[1, 0, 32, 0, 1, 7, 0, 4, 0, 1, 0, 1, 0, 1, b'a', 0, 0][..];
    for n in 0..=valid.len() {
        add(
            "ech_config",
            &ext(0xfe0d, &field(&ext(0xfe0d, &valid[..n]))),
        );
    }
    for (name, data) in [
        ("ech_key", &[1, 0, 32, 0, 0][..]),
        ("ech_suites", &[1, 0, 32, 0, 1, 7, 0, 0]),
        ("ech_kdf", &[1, 0, 32, 0, 1, 7, 0, 1, 0]),
        ("ech_aead", &[1, 0, 32, 0, 1, 7, 0, 2, 0, 1]),
        ("ech_name", &[1, 0, 32, 0, 1, 7, 0, 4, 0, 1, 0, 1, 0, 0]),
        (
            "ech_ext",
            &[1, 0, 32, 0, 1, 7, 0, 4, 0, 1, 0, 1, 0, 1, b'a', 0, 1, 0],
        ),
    ] {
        add(name, &ext(0xfe0d, &field(&ext(0xfe0d, data))));
    }
    let unknown = ext(0xffff, &[]);
    let version = ext(43, &[3, 4]);
    add("duplicate", &ext(0, &[]).repeat(2));
    add("unknown_duplicate", &unknown.repeat(2));
    add("forbidden_duplicate", &version.repeat(2));
    add(
        "unknown_first",
        &[unknown.clone(), version.clone()].concat(),
    );
    add("unknown_last", &[version.clone(), unknown.clone()].concat());
    add("malformed_last", &[unknown.clone(), ext(51, &[])].concat());
    add("forbidden_short", &[version, vec![0, 43, 0, 2, 3]].concat());
    let mut large = Vec::new();
    for kind in 0x8000..0x8200 {
        large.extend(ext(kind, &[]));
    }
    large.extend(ext(0x8000, &[]));
    add("late_duplicate", &large);
    cases
}

pub(super) fn check(ca: &'static [u8]) {
    use rustls::HandshakeKind::{Full, FullWithHelloRetryRequest, Resumed};
    let mut cfg = flight::encrypted_peer();
    Arc::make_mut(&mut cfg).send_tls13_tickets = 1;
    let mut provider = flight::protected_provider(false, flight::Cipher::Aes256);
    provider.kx_groups = vec![rustls::crypto::aws_lc_rs::kx_group::SECP256R1];
    let retry = server_with_provider(&version::TLS13, provider);
    let inputs = cases();
    let mut count = 0;
    for limit in [16384, 7] {
        let mut compare = |name: &str,
                           body: &[u8],
                           old: &Reference,
                           new: &Candidate,
                           peer: &Arc<ServerConfig>,
                           kind| {
            let (a, b) = flight::with_body(8, body, || {
                (
                    auth::observe_kind(old, peer, limit, "localhost"),
                    auth::observe_kind(new, peer, limit, "localhost"),
                )
            });
            assert!(a.0.rejected_with_alert(), "{name} {a:?}");
            assert_eq!(a.1, Some(kind), "{name}");
            assert_eq!(a, b, "{name} limit={limit}");
            count += 1;
        };
        let old = Reference::new(Some(ca), false);
        let new = Candidate::new(Some(ca), false);
        for (name, body) in &inputs {
            compare(name, body, &old, &new, &cfg, Full);
        }
        for (name, body) in [
            ("retry_key", ext(51, &[0, 23, 0, 1, 1])),
            ("retry_unknown", ext(0xffff, &[])),
        ] {
            compare(
                name,
                &field(&body),
                &old,
                &new,
                &retry,
                FullWithHelloRetryRequest,
            );
        }
        let old = configuration::reference(ca, false, false, b"h2");
        let new = configuration::native(ca, false, false, b"h2");
        for (name, data) in [
            ("sni_off", ext(0, &[])),
            ("bad_alpn", ext(16, &[0, 2, 1, b'x'])),
            ("mixed", [ext(23, &[]), ext(16, &[0, 2, 1, b'x'])].concat()),
            (
                "mixed_sni",
                [ext(0, &[]), ext(16, &[0, 2, 1, b'x'])].concat(),
            ),
            ("mixed_bad", [ext(0, &[]), ext(51, &[])].concat()),
        ] {
            compare(name, &field(&data), &old, &new, &cfg, Full);
        }
        let old = Reference::new(Some(ca), true);
        let new = Candidate::new(Some(ca), true);
        compare(
            "ticket_enabled",
            &field(&ext(35, &[])),
            &old,
            &new,
            &cfg,
            Full,
        );
        for (name, body) in [
            ("resumed_identity", ext(41, &[0, 0])),
            ("resumed_ticket", ext(35, &[])),
            ("resumed_ems", ext(23, &[])),
            ("resumed_duplicate", ext(23, &[]).repeat(2)),
        ] {
            assert!(auth::observe(&old, &cfg, limit).succeeded());
            assert!(auth::observe(&new, &cfg, limit).succeeded());
            compare(name, &field(&body), &old, &new, &cfg, Resumed);
        }
        // A P-256 retry picks SHA-384, withdrawing the SHA-256 identity
        // offered on the first flight. The second offer determines the error.
        assert!(auth::observe(&old, &cfg, limit).succeeded());
        assert!(auth::observe(&new, &cfg, limit).succeeded());
        compare(
            "withdrawn_identity",
            &field(&ext(41, &[0, 0])),
            &old,
            &new,
            &retry,
            FullWithHelloRetryRequest,
        );
    }
    eprintln!("{count} EncryptedExtensions comparisons");
}
