//! ClientHello decoding before the client rejects the message as out of sequence.
use super::*;
use ordering::{record, start};

fn hello(fields: &[u8], exts: &[(u16, &[u8])], tail: &[u8]) -> Vec<u8> {
    let mut msg = vec![1, 0, 0, 0, 3, 3];
    msg.extend([7; 32]);
    msg.push(0);
    msg.extend(fields);
    let pos = msg.len();
    msg.extend([0, 0]);
    for &(ty, body) in exts {
        msg.extend(ty.to_be_bytes());
        msg.extend((body.len() as u16).to_be_bytes());
        msg.extend(body);
    }
    let n = (msg.len() - pos - 2) as u16;
    msg[pos..pos + 2].copy_from_slice(&n.to_be_bytes());
    msg.extend(tail);
    let len = (msg.len() - 4) as u32;
    msg[1..4].copy_from_slice(&len.to_be_bytes()[1..]);
    msg
}

const FIELDS: &[u8] = &[0, 2, 0xc0, 0x2f, 1, 0];
const PSK: &[u8] = &[0, 7, 0, 1, 1, 0, 0, 0, 0, 0, 2, 1, 1];
const EXTENSIONS: &[(u16, &[u8])] = &[
    (0, &[0, 4, 0, 0, 1, b'a']),
    (5, &[1, 0, 0, 0, 0]),
    (10, &[0, 2, 0, 29]),
    (11, &[1, 0]),
    (13, &[0, 2, 4, 3]),
    (16, &[0, 3, 2, 104, 50]),
    (19, &[1, 0]),
    (20, &[1, 0]),
    (23, &[]),
    (27, &[2, 0, 1]),
    (35, &[1]),
    (42, &[]),
    (43, &[2, 3, 4]),
    (44, &[0, 1, 1]),
    (45, &[1, 1]),
    (47, &[0, 3, 0, 1, 1]),
    (51, &[0, 5, 0, 29, 0, 1, 1]),
    (57, &[1]),
    (58, &[1, 2]),
    (0xff01, &[0]),
    (0xfe0d, &[0, 0, 1, 0, 1, 2, 0, 0, 0, 1, 1]),
    (0xfd00, &[2, 0, 1]),
    (41, PSK),
];

fn cases(mut visit: impl FnMut(String, Vec<u8>)) {
    for fields in [&[0, 0, 1, 0][..], &[0, 1, 0, 1, 0], &[0, 2, 0, 1, 0]] {
        visit(format!("fields{fields:?}"), hello(fields, &[], &[]));
    }
    for (k, v) in [
        (0, &[0, 2, 1, 0][..]),
        (41, &[0, 3, 0, 1, 1]),
        (41, &[&PSK[..9], &[0, 0]].concat()),
        (51, &[0, 0]),
        (5, &[1, 0, 2, 0, 0, 0, 0]),
    ] {
        visit(format!("{k} extra"), hello(FIELDS, &[(k, v)], &[]));
    }
    for (name, body) in [
        ("OCSP truncated responder", &[1, 0, 2, 0, 1, 0, 0][..]),
        ("OCSP requests", &[1, 0, 3, 0, 1, 5, 0, 2, 1, 2]),
    ] {
        visit(name.into(), hello(FIELDS, &[(5, body)], &[]));
    }
    visit("trailing".into(), hello(FIELDS, &[], &[0]));
    for (name, msg, _) in samples() {
        visit(name.into(), msg);
    }
    visit(
        "unknown duplicate".into(),
        hello(FIELDS, &[(0xaaaa, &[]), (0xbbbb, &[]), (0xaaaa, &[])], &[]),
    );
    visit(
        "short binder".into(),
        hello(FIELDS, &[(41, &[&PSK[..9], &[0, 1, 0]].concat())], &[]),
    );
    for &(k, v) in EXTENSIONS {
        for i in 0..=v.len() {
            visit(format!("{k} p{i}"), hello(FIELDS, &[(k, &v[..i])], &[]));
        }
        for x in [
            &[0][..],
            &[0, 0],
            &[0, 1, 0],
            &[1],
            &[1, 0],
            &[0, 2, 0, 0],
            &[0, 3, 0, 0, 0],
            &[0, 4, 0, 0, 1, 255],
            &[0, 4, 0, 0, 1, 32],
            &[0, 1, 1],
            &[2, 0, 1],
            &[2],
        ] {
            visit(format!("{k} {x:?}"), hello(FIELDS, &[(k, x)], &[]));
        }
        visit(
            format!("{k} tail"),
            hello(FIELDS, &[(k, &[v, &[1]].concat())], &[]),
        );
        visit(format!("{k} dup"), hello(FIELDS, &[(k, v), (k, &[])], &[]));
    }
}

fn samples() -> [(&'static str, Vec<u8>, u8); 6] {
    [
        ("complete", hello(FIELDS, EXTENSIONS, &[]), 10),
        (
            "names",
            hello(FIELDS, &[(0, &[0, 8, 0, 0, 1, 65, 0, 0, 1, 66])], &[]),
            50,
        ),
        ("alpn", hello(FIELDS, &[(16, &[0, 1, 0])], &[]), 50),
        (
            "share",
            hello(FIELDS, &[(51, &[0, 4, 0, 29, 0, 0])], &[]),
            50,
        ),
        ("binder", hello(FIELDS, &[(41, &PSK[..11])], &[]), 50),
        ("order", hello(FIELDS, &[(41, PSK), (42, &[])], &[]), 47),
    ]
}

pub(crate) fn check(ca: &'static [u8]) {
    let old = Reference::new(Some(ca), false);
    let new = Candidate::new(Some(ca), false);
    let mut count = 0;
    cases(|name, msg| {
        for after in [false, true] {
            let (wire, limit) = if after {
                ([record(&msg[..1]), record(&msg[1..])].concat(), 7)
            } else {
                (record(&msg), 16384)
            };
            let mut peer = start(after, wire, limit);
            let a = retry::observe(&old, &mut peer);
            let b = retry::observe(&new, &mut peer);
            assert_eq!(a, b, "{name} retry={after}");
            assert_eq!(a.0, io::ErrorKind::InvalidData);
            assert_eq!(a.2, 1 + usize::from(after));
            assert!(matches!(a.3.as_slice(), [21, 3, 3, 0, 2, 2, 10 | 47 | 50]));
            count += 1;
        }
    });
    let mut post = 0;
    for legacy in [true, false] {
        let cfg = flight::protected_peer(legacy, flight::Cipher::Aes128);
        for (name, msg, _) in samples() {
            let a = auth::observe_post(&old, &cfg, 7, &[&msg]);
            let b = auth::observe_post(&new, &cfg, 7, &[&msg]);
            assert_eq!(a, b, "{name} tls12={legacy}");
            assert!(a.rejected_with_alert(), "{name} {a:?}");
            post += 1;
        }
    }
    eprintln!("Misplaced ClientHello: {count} initial/retry, {post} protected comparisons");
}

#[cfg(any(windows, all(target_os = "linux", target_arch = "x86_64")))]
pub(crate) fn measure() {
    let old = Reference::new(None, false);
    let new = Candidate::new(None, false);
    for (name, msg, code) in samples() {
        let mut a = start(false, record(&msg), 16384);
        let mut b = start(false, record(&msg), 16384);
        let expected = retry::observe(&old, &mut a);
        assert_eq!(expected.3.last(), Some(&code), "{name}");
        assert_eq!(retry::observe(&new, &mut b), expected);
        bench::counter::compare(
            &format!("misplaced_{name}"),
            if cfg!(feature = "allocations") { 32 } else { 4 },
            || assert_eq!(a.run(&old).kind(), io::ErrorKind::InvalidData),
            || assert_eq!(b.run(&new).kind(), io::ErrorKind::InvalidData),
        );
    }
}
