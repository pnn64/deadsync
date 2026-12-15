//! Compare importing local CA files separately from validating peer chains.
use deadlib_net::ConnectorBuilder;
use std::io;

fn reference(der: &[u8], add: bool) -> io::Result<()> {
    let b = reference_net::TlsConfigBuilder::default();
    if add {
        b.add_root_certificate(der)?;
    } else {
        b.with_root_certificates([der])?;
    }
    Ok(())
}
fn native(der: &[u8], add: bool) -> io::Result<()> {
    let b = ConnectorBuilder::default();
    if add {
        b.add_root_certificate(der)?;
    } else {
        b.with_root_certificates([der])?;
    }
    Ok(())
}

// Minimal local trust anchors. Import extracts the subject, public key and
// constraints without authenticating the certificate's own signature.
fn root(version: Option<u8>, mismatch: bool, extensions: &[u8]) -> Vec<u8> {
    fn wrap(tag: u8, body: &[u8]) -> Vec<u8> {
        assert!(body.len() < 128);
        [&[tag, body.len() as u8][..], body].concat()
    }
    let mut tbs = Vec::new();
    if let Some(v) = version {
        tbs.extend([0xa0, 3, 2, 1, v]);
    }
    tbs.extend([2, 1, 1]);
    for _ in 0..5 {
        tbs.extend([48, 0]);
    }
    if !extensions.is_empty() {
        tbs.extend(wrap(0xa3, &wrap(48, extensions)));
    }
    let mut cert = wrap(48, &tbs);
    if mismatch {
        cert.extend([48, 2, 5, 0]);
    } else {
        cert.extend([48, 0]);
    }
    cert.extend([3, 2, 0, 1]);
    wrap(48, &cert)
}
const BASIC: &[u8] = &[48, 9, 6, 3, 85, 29, 19, 4, 2, 48, 0];
pub(crate) fn check(ca: &[u8]) {
    let mut count = 0;
    let mut compare = |label: &str, der: &[u8]| {
        for add in [false, true] {
            let describe = |e: io::Error| (e.kind(), e.to_string());
            let a = reference(der, add).map_err(describe);
            let b = native(der, add).map_err(describe);
            assert_eq!(a, b, "{label}, add={add}, der={der:?}");
            count += 1;
        }
    };
    compare("valid", ca);
    for n in [0, 1, 2, 3, 4, 5, ca.len() / 2, ca.len() - 1] {
        compare("short", &ca[..n]);
    }
    compare("trailing", &[ca, &[0]].concat());
    compare("empty", &[48, 0]);
    compare("pem", b"-----BEGIN CERTIFICATE-----");
    for version in [None, Some(0), Some(1), Some(2), Some(3)] {
        compare("plain", &root(version, false, &[]));
        compare("mismatch", &root(version, true, &[]));
        compare("basic", &root(version, false, BASIC));
        compare("duplicate", &root(version, false, &BASIC.repeat(2)));
    }
    eprintln!("{count} root import comparisons passed");
}

#[cfg(any(windows, all(target_os = "linux", target_arch = "x86_64")))]
pub(crate) fn measure(ca: &[u8]) {
    use std::hint::black_box;
    for (label, der) in [
        ("short", &ca[..ca.len() - 1]),
        ("version", root(Some(1), false, &[]).as_slice()),
        ("algorithm", root(Some(2), true, &[]).as_slice()),
        (
            "duplicate",
            root(Some(2), false, &BASIC.repeat(2)).as_slice(),
        ),
    ] {
        for add in [false, true] {
            let op = if add { "add" } else { "replace" };
            super::super::bench::counter::compare(
                &format!("root_{op}_{label}"),
                1024,
                || {
                    black_box(reference(black_box(der), add).unwrap_err());
                },
                || {
                    black_box(native(black_box(der), add).unwrap_err());
                },
            );
        }
    }
}
