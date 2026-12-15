//! Exercise CertificateRequest decoding using a real local handshake.
use super::*;

fn field(data: &[u8]) -> Vec<u8> {
    let mut out = u16::try_from(data.len()).unwrap().to_be_bytes().to_vec();
    out.extend_from_slice(data);
    out
}

fn modern(ext: &[u8]) -> Vec<u8> {
    let mut out = vec![0];
    out.extend(field(ext));
    out
}

fn extension(ty: u16, data: &[u8]) -> Vec<u8> {
    let mut out = ty.to_be_bytes().to_vec();
    out.extend(field(data));
    out
}

const SIG: &[u8] = &[0, 13, 0, 4, 0, 2, 4, 3];

fn names(tls12: bool, data: &[u8]) -> Vec<u8> {
    if tls12 {
        let mut v = vec![1, 1, 0, 2, 4, 3];
        v.extend_from_slice(data);
        v
    } else {
        modern(&[SIG, &extension(47, data)].concat())
    }
}

pub(super) fn late_name(tls12: bool) -> Vec<u8> {
    let mut many = [0, 1, 1].repeat(128);
    many.extend([0, 2, 1]);
    names(tls12, &field(&many))
}

pub(super) fn duplicate() -> Vec<u8> {
    let mut unknown = Vec::new();
    for ty in 64000..64128 {
        unknown.extend(extension(ty, &[]));
    }
    unknown.extend(extension(64003, &[]));
    modern(&unknown)
}

pub(super) fn empty_list(tls12: bool) -> Vec<u8> {
    if tls12 {
        vec![0, 0, 2, 4, 3, 0, 0]
    } else {
        modern(&[SIG, &extension(27, &[0])].concat())
    }
}

pub(super) fn check(ca: &'static [u8]) {
    let old = Reference::new(Some(ca), false);
    let new = Candidate::new(Some(ca), false);
    let mut count = 0;
    for tls12 in [true, false] {
        let peer = auth::request_peer(ca, tls12);
        let mut compare = |name: &str, body: &[u8]| {
            for limit in [16384, 7] {
                let run = || {
                    (
                        auth::observe(&old, &peer, limit),
                        auth::observe(&new, &peer, limit),
                    )
                };
                let (a, b) = if name == "valid" {
                    run()
                } else {
                    flight::with_body(13, body, run)
                };
                assert_eq!(a.succeeded(), name == "valid", "{name} {a:?}");
                assert_eq!(a, b, "tls12={tls12} {name} limit={limit}");
                count += 1;
            }
        };
        compare("valid", &[]);
        for (case, data) in [
            ("empty", &[][..]),
            ("short_prefix", &[2, 1]),
            ("missing_len", &[1, 1]),
            ("short_len", &[1, 1, 0]),
            ("short_data", &[1, 1, 0, 4, 0, 1]),
        ] {
            compare(case, data);
        }
        for (case, data) in [
            ("names_none", &[][..]),
            ("names_one", &[0]),
            ("names_truncated", &[0, 1]),
            ("name_one", &[0, 1, 0]),
            ("name_short", &[0, 3, 0, 2, 1]),
            ("name_empty", &[0, 2, 0, 0]),
            ("name_second", &[0, 5, 0, 1, 1, 0, 0]),
            ("names_extra", &[0, 0, 1]),
        ] {
            compare(case, &names(tls12, data));
        }
        compare("late_name", &late_name(tls12));
        compare("empty_list", &empty_list(tls12));
        if tls12 {
            for (case, data) in [
                ("zero", &[0][..]),
                ("no_schemes", &[1, 1, 0, 0, 0, 0]),
                ("no_schemes_short", &[1, 1, 0, 0]),
                ("odd", &[1, 1, 0, 1, 4, 0, 0]),
                ("odd_short", &[1, 1, 0, 1, 4]),
                ("many_types", &[3, 1, 2, 64, 0, 2, 4, 3, 0, 1, 0]),
                ("trailing", &[1, 1, 0, 2, 4, 3, 0, 0, 255]),
            ] {
                compare(case, data);
            }
            continue;
        }
        for (case, data) in [
            ("no_ext", &[0, 0, 0][..]),
            ("bad_context", &[1, 7, 0, 0]),
            ("bad_context_ext", &[1, 7, 0, 1, 0]),
            ("extra", &[0, 0, 0, 1]),
        ] {
            compare(case, data);
        }
        for (case, data) in [
            ("type_one", &[0][..]),
            ("ext_no_length", &[0, 13]),
            ("ext_short", &[0, 13, 0, 2, 0]),
            ("unknown", &[255, 255, 0, 1, 0]),
            ("unknown_twice", &[255, 255, 0, 0, 255, 255, 0, 0]),
            ("unknown_short", &[255, 255, 0, 0, 255, 255, 0, 1]),
            ("cert_sig", &[0, 50, 0, 1, 1]),
            ("sig_omit", &[0, 13, 0, 0]),
            ("sig_zero", &[0, 13, 0, 2, 0, 0]),
            ("sig_zero_tail", &[0, 13, 0, 3, 0, 0, 1]),
            ("sig_zero_dup", &[0, 13, 0, 2, 0, 0, 0, 13, 0, 0]),
            ("sig_short", &[0, 13, 0, 3, 0, 2, 4]),
            ("sig_odd", &[0, 13, 0, 3, 0, 1, 4]),
            ("sig_tail", &[0, 13, 0, 5, 0, 2, 4, 3, 1]),
        ] {
            compare(case, &modern(data));
        }
        for (case, data) in [
            ("compress_missing", &[][..]),
            ("compress_odd", &[1, 0]),
            ("compress_short", &[2, 0]),
            ("compress_tail", &[2, 0, 1, 1]),
        ] {
            compare(case, &modern(&[SIG, &extension(27, data)].concat()));
        }
        for (case, ty, data) in [
            ("sig_duplicate", 13, &[0, 2, 4, 3][..]),
            ("names_duplicate", 47, &[0, 0]),
            ("compression_duplicate", 27, &[2, 0, 1]),
            ("low_duplicate", 1, &[]),
            ("high_duplicate", 0xfffe, &[]),
        ] {
            let item = extension(ty, data);
            compare(case, &modern(&[item.as_slice(), item.as_slice()].concat()));
        }
        for (case, extra) in [
            ("dup_empty", &[0, 13, 0, 0][..]),
            ("dup_short", &[0, 13, 0, 1]),
        ] {
            compare(case, &modern(&[SIG, extra].concat()));
        }
        let high = extension(64, &[]);
        compare(
            "duplicate_across_high_id",
            &modern(&[SIG, &high, SIG].concat()),
        );
        compare(
            "duplicate_boundary",
            &modern(&[high.as_slice(), &extension(63, &[]), &high].concat()),
        );
        compare("late_duplicate", &duplicate());
    }
    assert_eq!(count, 142);
    eprintln!("{count} request wire checks passed");
}
