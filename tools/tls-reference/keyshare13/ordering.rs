//! Handshake messages arriving in the wrong state.
use super::*;
use rustls::HandshakeKind::{Full, Resumed};

pub(super) fn record(msg: &[u8]) -> Vec<u8> {
    let mut wire = vec![22, 3, 3];
    wire.extend((msg.len() as u16).to_be_bytes());
    wire.extend(msg);
    wire
}

pub(super) fn start(after: bool, wire: Vec<u8>, limit: usize) -> Peer {
    if after {
        Peer::new(
            server_hello(&[0; 32], true, &field(&P256.to_be_bytes())),
            wire,
            limit,
        )
    } else {
        Peer::new(wire, vec![], limit)
    }
}

fn resumed<C: Client>(
    ca: &'static [u8],
    cfg: &Arc<ServerConfig>,
    msg: &[u8],
    legacy: bool,
) -> auth::Observation {
    let client = C::new(Some(ca), true);
    let attempt = || auth::observe_kind(&client, cfg, 7, "localhost");
    let (first, kind) = attempt();
    assert!(first.succeeded());
    assert_eq!(kind, Some(Full));
    let (failed, kind) = flight::with_message(20, msg, attempt);
    assert_eq!(kind, Some(Resumed));
    assert!(failed.rejected_with_alert(), "{failed:?}");
    let (next, kind) = attempt();
    assert!(next.succeeded());
    assert_eq!(kind, Some(if legacy { Resumed } else { Full }));
    failed
}

pub(crate) fn check(ca: &'static [u8]) {
    let old = Reference::new(Some(ca), false);
    let new = Candidate::new(Some(ca), false);
    let messages = post::cases();
    let mut initial = 0;
    for after in [false, true] {
        for (name, msg) in &messages {
            if msg[0] == 2 {
                continue;
            }
            for limit in [16384, 7] {
                let wire = if limit == 7 {
                    [record(&msg[..1]), record(&msg[1..])].concat()
                } else {
                    record(msg)
                };
                let mut peer = start(after, wire, limit);
                let a = retry::observe(&old, &mut peer);
                let b = retry::observe(&new, &mut peer);
                assert_eq!(a, b, "start {name} after={after} limit={limit}");
                assert_eq!(a.0, io::ErrorKind::InvalidData);
                assert_eq!(a.2, 1 + usize::from(after));
                assert!(matches!(a.3.as_slice(), [21, 3, 3, 0, 2, 2, 10 | 50]));
                initial += 1;
            }
        }
    }
    let mut count = 0;
    for legacy in [true, false] {
        let mut cfg = flight::protected_peer(legacy, flight::Cipher::Aes128);
        Arc::make_mut(&mut cfg).send_tls13_tickets = 1;
        let requested = auth::request_peer(ca, legacy);
        let mut compare =
            |peer: &Arc<ServerConfig>, target: u8, name: &str, msg: &[u8], limit: usize| {
                let (a, b) = flight::with_message(target, msg, || {
                    (
                        auth::observe(&old, peer, limit),
                        auth::observe(&new, peer, limit),
                    )
                });
                assert_eq!(a, b, "tls12={legacy} target={target} {name} limit={limit}");
                assert!(a.rejected_with_alert(), "{target} {name} {a:?}");
                count += 1;
            };
        for &target in if legacy {
            &[11, 12, 14, 20]
        } else {
            &[8, 11, 15, 20]
        } {
            for (name, msg) in &messages {
                // A request is legal here until the peer has already sent one.
                let optional = if legacy { target == 14 } else { target == 11 };
                if msg[0] == target {
                    continue;
                }
                if optional {
                    compare(&requested, target, name, msg, 7);
                    if msg[0] == 13 {
                        continue;
                    }
                }
                compare(&cfg, target, name, msg, 16384);
            }
        }
        if legacy {
            let stapled = certificates::status_peer(&cfg);
            for target in [22, 12] {
                compare(&stapled, target, "stapled", post::FINISHED, 7);
            }
        }
        for msg in [&[14, 0, 0, 0][..], post::SHORT] {
            let a = resumed::<Reference>(ca, &cfg, msg, legacy);
            assert_eq!(a, resumed::<Candidate>(ca, &cfg, msg, legacy));
            count += 1;
        }
    }
    eprintln!("Handshake ordering: {initial} initial, {count} negotiated comparisons");
}

#[cfg(any(windows, all(target_os = "linux", target_arch = "x86_64")))]
pub(crate) fn measure() {
    let old = Reference::new(None, false);
    let new = Candidate::new(None, false);
    for (name, after) in [("initial", false), ("retry", true)] {
        let mut a = start(after, record(post::FINISHED), 16384);
        let mut b = start(after, record(post::FINISHED), 16384);
        let expected = retry::observe(&old, &mut a);
        assert_eq!(retry::observe(&new, &mut b), expected);
        bench::counter::compare(
            &format!("ordering_{name}"),
            if cfg!(feature = "allocations") { 32 } else { 4 },
            || assert_eq!(a.run(&old).kind(), io::ErrorKind::InvalidData),
            || assert_eq!(b.run(&new).kind(), io::ErrorKind::InvalidData),
        );
    }
}
