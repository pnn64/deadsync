//! TLS 1.2 resumption after a verified handshake, including rejection
//! before ChangeCipherSpec and renewal on an authenticated connection.
use super::*;
pub(crate) mod ccs;
use rustls::HandshakeKind::{Full, Resumed};

fn issuer() -> Arc<ServerConfig> {
    let keys = rustls::crypto::aws_lc_rs::Ticketer::new().unwrap();
    renewal::peer(&server(&version::TLS12), &keys, 3600, false)
}

fn connect(client: &impl Client, cfg: &Arc<ServerConfig>, kind: rustls::HandshakeKind) -> u16 {
    let (result, observed, suite) = auth::observe_suite(client, cfg);
    assert!(result.succeeded(), "{result:?}");
    assert_eq!(observed, Some(kind));
    suite
}

const TICKETS: &[(&str, &[u8])] = &[
    ("empty", &[]),
    ("one", &[1]),
    ("two", &[1, 2]),
    ("lifetime", &[1, 2, 3]),
    ("length_absent", &[0, 0, 0, 1]),
    ("length", &[0, 0, 0, 1, 0]),
    ("truncated", &[0, 0, 0, 1, 0, 2, 42]),
    ("maximum", &[255, 255, 255, 255, 255, 255]),
    ("extra_empty", &[0, 0, 0, 1, 0, 0, 42]),
    ("trailing", &[0, 0, 0, 1, 0, 1, 42, 43]),
];

fn record(data: &[u8]) -> Vec<u8> {
    let mut msg = vec![22, 3, 3];
    msg.extend((data.len() as u16).to_be_bytes());
    msg.extend(data);
    msg
}

fn cases(suite: u16) -> Vec<(&'static str, Vec<u8>)> {
    let ems = &[0, 23, 0, 0];
    let changed = if suite == 0xc02b { 0xc02c } else { 0xc02b };
    let msg = |suite, extensions: &[u8]| hello(&[0; 32], false, suite, extensions);
    let mut cases = vec![
        ("suite", msg(changed, ems)),
        ("ems", msg(suite, &[])),
        ("both", msg(changed, &[])),
    ];
    let prefix = msg(suite, &[0, 23, 0, 0, 0, 35, 0, 0]);
    for &(name, body) in TICKETS {
        let mut ticket = vec![4, 0, 0, body.len() as u8];
        ticket.extend(body);
        let mut joined = prefix[5..].to_vec();
        joined.extend(&ticket);
        cases.push(("joined", record(&joined)));
        for i in 1..ticket.len() {
            let mut split = prefix.clone();
            split.extend(record(&ticket[..i]));
            split.extend(record(&ticket[i..]));
            cases.push(("split", split));
        }
        let mut standard = prefix.clone();
        standard.extend(record(&ticket));
        cases.push((name, standard));
    }
    cases
}

pub(crate) fn check(ca: &'static [u8]) {
    let mut count = 0;
    for cfg in [server(&version::TLS12), issuer()] {
        let old = Reference::new(Some(ca), true);
        let new = Candidate::new(Some(ca), true);
        let suite = connect(&old, &cfg, Full);
        assert_eq!(connect(&new, &cfg, Full), suite);
        for (name, msg) in cases(suite) {
            for limit in [16384, 7] {
                let mut peer = Peer::new(msg.clone(), vec![], limit);
                let a = retry::observe(&old, &mut peer);
                let b = retry::observe(&new, &mut peer);
                assert_eq!(a.0, io::ErrorKind::InvalidData);
                assert_eq!(a.2, 1);
                assert_eq!(a, b, "{name} limit={limit}");
                if matches!(name, "suite" | "ems" | "both") {
                    assert!(a.3.is_empty());
                } else {
                    assert_eq!(a.3, [21, 3, 3, 0, 2, 2, 50]);
                }
                count += 1;
            }
        }
        assert_eq!(connect(&old, &cfg, Resumed), suite);
        assert_eq!(connect(&new, &cfg, Resumed), suite);
    }
    let cfg = issuer();
    for &(name, body) in TICKETS {
        for resumed in [false, true] {
            for limit in [16384, 7] {
                let old = Reference::new(Some(ca), true);
                let new = Candidate::new(Some(ca), true);
                if resumed {
                    connect(&old, &cfg, Full);
                    connect(&new, &cfg, Full);
                }
                let (a, b) = flight::with_body(4, body, || {
                    (
                        auth::observe_kind(&old, &cfg, limit, "localhost"),
                        auth::observe_kind(&new, &cfg, limit, "localhost"),
                    )
                });
                assert_eq!(a.1, Some(if resumed { Resumed } else { Full }));
                assert!(a.0.rejected_with_alert(), "{a:?}");
                assert_eq!(a, b, "{name} resumed={resumed} limit={limit}");
                connect(&old, &cfg, a.1.unwrap());
                connect(&new, &cfg, a.1.unwrap());
                count += 1;
            }
        }
    }
    eprintln!("TLS 1.2 resumption: {count} comparisons");
}

// Reuse an authenticated session for the entire batch. Each attempt
// fails before Finished, so the session must remain available afterward.
#[cfg(any(windows, all(target_os = "linux", target_arch = "x86_64")))]
pub(crate) fn measure(ca: &'static [u8], ccs: bool) {
    let cfg = issuer();
    let old = Reference::new(Some(ca), true);
    let new = Candidate::new(Some(ca), true);
    let suite = connect(&old, &cfg, Full);
    assert_eq!(connect(&new, &cfg, Full), suite);
    let (label, inputs, names) = if ccs {
        (
            "ccs",
            ccs::cases(suite),
            [
                "long",
                "application",
                "wrong_ticket",
                "bad_ticket",
                "split_finished",
                "renew_partial",
            ],
        )
    } else {
        (
            "resumption",
            cases(suite),
            [
                "suite",
                "ems",
                "lifetime",
                "length",
                "truncated",
                "trailing",
            ],
        )
    };
    for name in names {
        let msg = &inputs.iter().find(|(id, _)| *id == name).unwrap().1;
        let mut a = Peer::new(msg.clone(), vec![], 16384);
        let mut b = Peer::new(msg.clone(), vec![], 16384);
        let expected = retry::observe(&old, &mut a);
        assert_eq!(retry::observe(&new, &mut b), expected);
        bench::counter::compare(
            &format!("tls12_{label}_{name}"),
            if cfg!(feature = "allocations") { 32 } else { 4 },
            || assert_eq!(a.run(&old).kind(), io::ErrorKind::InvalidData),
            || assert_eq!(b.run(&new).kind(), io::ErrorKind::InvalidData),
        );
    }
    assert_eq!(connect(&old, &cfg, Resumed), suite);
    assert_eq!(connect(&new, &cfg, Resumed), suite);
}
