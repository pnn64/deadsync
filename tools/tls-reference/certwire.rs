//! Compare Certificate list framing, TLS 1.3 entry extensions and TLS 1.2
//! CertificateStatus messages independently of certificate trust.
use super::*;

fn list(tls12: bool, entries: &[u8]) -> Vec<u8> {
    let mut v = Vec::new();
    if !tls12 {
        v.push(0);
    }
    v.extend_from_slice(&(entries.len() as u32).to_be_bytes()[1..]);
    v.extend_from_slice(entries);
    v
}

pub(super) fn status(tls12: bool, body: &[u8]) -> (u8, Vec<u8>) {
    if tls12 {
        return (22, body.to_vec());
    }
    let mut ext = vec![0, 5];
    ext.extend_from_slice(&(body.len() as u16).to_be_bytes());
    ext.extend_from_slice(body);
    (11, extensions(&std::fs::read("leaf.der").unwrap(), &ext))
}

fn extensions(der: &[u8], ext: &[u8]) -> Vec<u8> {
    let mut entry = (der.len() as u32).to_be_bytes()[1..].to_vec();
    entry.extend_from_slice(der);
    entry.extend_from_slice(&(ext.len() as u16).to_be_bytes());
    entry.extend_from_slice(ext);
    list(false, &entry)
}

pub(super) fn check(ca: &'static [u8]) {
    let old = Reference::new(Some(ca), false);
    let new = Candidate::new(Some(ca), false);
    let mut count = 0;
    for tls12 in [true, false] {
        let base = if tls12 {
            server(&version::TLS12)
        } else {
            flight::encrypted_peer()
        };
        let stapled = certificates::status_peer(&base);
        let mut compare = |name: &str, kind: u8, body: &[u8]| {
            let cfg = if kind == 22 || name == "stapled" {
                &stapled
            } else {
                &base
            };
            for limit in [16384, 7] {
                let run = || {
                    (
                        auth::observe(&old, cfg, limit),
                        auth::observe(&new, cfg, limit),
                    )
                };
                let (a, b) = if kind == 0 {
                    run()
                } else {
                    flight::with_body(kind, body, run)
                };
                assert_eq!(a.succeeded(), name == "stapled", "{name}: {a:?}");
                assert_eq!(a, b, "tls12={tls12} {name} limit={limit}");
                count += 1;
            }
        };
        compare("stapled", 0, &[]);
        for (case, data) in [
            ("list_none", &[][..]),
            ("list_one", &[0]),
            ("list_two", &[0, 0]),
            ("empty", &[0, 0, 0]),
            ("oversize", &[1, 0, 1]),
            ("maximum", &[1, 0, 0]),
            ("list_short", &[0, 0, 2, 0]),
            ("list_trailing", &[0, 0, 0, 0]),
            ("entry_none", &[0, 0, 1, 1]),
            ("entry_two", &[0, 0, 2, 0, 1]),
            ("entry_short", &[0, 0, 4, 0, 0, 2, 0]),
            ("empty_der", &[0, 0, 3, 0, 0, 0]),
            ("corrupt_and_trailing", &[0, 0, 1, 1, 1]),
        ] {
            let mut wire = Vec::new();
            if !tls12 {
                wire.push(0);
            }
            wire.extend_from_slice(data);
            compare(case, 11, &wire);
        }
        let mut entries = vec![0, 0, 0];
        if !tls12 {
            entries.extend([0, 0]);
        }
        entries.push(0);
        compare("second_entry", 11, &list(tls12, &entries));
        let long = entries[..entries.len() - 1].repeat(10);
        compare("long", 11, &list(tls12, &long));
        let mut late = long;
        late.push(1);
        compare("late_error", 11, &list(tls12, &late));
        for (name, data) in [
            ("no_type", &[][..]),
            ("wrong_type", &[2]),
            ("wrong_status", &[2, 0, 0, 0]),
            ("no_len", &[1]),
            ("short_len", &[1, 0, 0]),
            ("short_status", &[1, 0, 0, 2, 1]),
            ("empty_status", &[1, 0, 0, 0]),
            ("empty_and_trailing", &[1, 0, 0, 0, 1]),
            ("trailing_status", &[1, 0, 0, 1, 1, 2]),
        ] {
            let (kind, body) = status(tls12, data);
            compare(name, kind, &body);
        }
        if !tls12 {
            for (name, data) in [
                ("no_context", &[][..]),
                ("short_context", &[2, 1]),
                ("context", &[1, 1, 0, 0, 0]),
                ("bad_context_list", &[1, 1, 0, 0, 1]),
                ("one_ext_len", &[0, 0, 0, 4, 0, 0, 0, 0]),
                ("ext_short", &[0, 0, 0, 5, 0, 0, 0, 0, 1]),
            ] {
                compare(name, 11, data);
            }
            for (name, ext) in [
                ("none", &[][..]),
                ("ext_byte", &[0]),
                ("no_ext_size", &[0, 5]),
                ("missing_ext_data", &[0, 5, 0, 1]),
                ("unknown", &[0, 13, 0, 0]),
                ("unknown_truncated", &[255, 255, 0, 1]),
                ("unknown_type", &[255, 255, 0, 0]),
                ("single_status", &[0, 5, 0, 5, 1, 0, 0, 1, 1]),
                (
                    "dup",
                    &[0, 5, 0, 5, 1, 0, 0, 1, 1, 0, 5, 0, 5, 1, 0, 0, 1, 2],
                ),
                ("dup_empty", &[0, 5, 0, 5, 1, 0, 0, 1, 1, 0, 5, 0, 0]),
                ("dup_truncated", &[0, 5, 0, 5, 1, 0, 0, 1, 1, 0, 5, 0, 1]),
                ("second_unknown", &[0, 5, 0, 5, 1, 0, 0, 1, 1, 0, 10, 0, 0]),
                ("second_short", &[0, 5, 0, 5, 1, 0, 0, 1, 1, 0]),
            ] {
                compare(name, 11, &extensions(&[], ext));
            }
        }
    }
    assert_eq!(count, 142);
    eprintln!("{count} certificate wire checks passed");
}
