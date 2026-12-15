//! ServerHello pre_shared_key selection with and without a real ticket.
use super::*;

const VERSION: &[u8] = &[0, 43, 0, 2, 3, 4];
const ZERO: &[u8] = &[0, 41, 0, 2, 0, 0];
const ONE: &[u8] = &[0, 41, 0, 2, 0, 1];

fn issuer() -> Arc<ServerConfig> {
    let mut provider = rustls::crypto::aws_lc_rs::default_provider();
    provider.cipher_suites =
        vec![rustls::crypto::aws_lc_rs::cipher_suite::TLS13_AES_256_GCM_SHA384];
    let mut cfg = server_with_provider(&version::TLS13, provider);
    Arc::make_mut(&mut cfg).send_tls13_tickets = 1;
    cfg
}

fn cases() -> Vec<(&'static str, Vec<u8>)> {
    let key = share(HYBRID, &[7]);
    let key = key.as_slice();
    let msg = |suite, fields: &[&[u8]]| hello(&[0; 32], false, suite, &fields.concat());
    vec![
        ("zero", msg(0x1302, &[VERSION, key, ZERO])),
        ("one", msg(0x1302, &[VERSION, ONE, key])),
        (
            "max",
            msg(0x1302, &[VERSION, key, &[0, 41, 0, 2, 255, 255]]),
        ),
        ("hash", msg(0x1301, &[VERSION, key, ZERO])),
        ("hash_index", msg(0x1303, &[VERSION, ONE, key])),
        ("absent_share", msg(0x1302, &[VERSION, ONE])),
        (
            "unoffered_group",
            msg(0x1302, &[VERSION, ONE, &share(0xfefe, &[1])]),
        ),
        (
            "empty_key",
            msg(0x1302, &[VERSION, ONE, &share(HYBRID, &[])]),
        ),
        ("empty", msg(0x1302, &[VERSION, key, &[0, 41, 0, 0]])),
        ("short", msg(0x1302, &[VERSION, key, &[0, 41, 0, 1, 1]])),
        (
            "trailing",
            msg(0x1302, &[VERSION, key, &[0, 41, 0, 3, 0, 1, 0]]),
        ),
        ("duplicate", msg(0x1302, &[VERSION, key, ONE, ZERO])),
        (
            "truncated",
            msg(0x1302, &[VERSION, key, ONE, &[0, 41, 0, 2, 0]]),
        ),
        ("legacy", msg(0x1302, &[ONE, key, &[0, 43, 0, 2, 3, 3]])),
        ("version", msg(0x1302, &[ONE, key, &[0, 43, 0, 2, 3, 5]])),
    ]
}

fn seed(client: &impl Client, cfg: &Arc<ServerConfig>) {
    let (result, kind) = auth::observe_kind(client, cfg, 16384, "localhost");
    assert!(result.succeeded());
    assert_eq!(kind, Some(rustls::HandshakeKind::Full));
}

fn offered_ticket(records: &[u8]) -> bool {
    retry::extensions(&retry::message(records))
        .iter()
        .any(|(id, _)| *id == 41)
}

pub(crate) fn check(ca: &'static [u8]) {
    let cfg = issuer();
    let old = Reference::new(Some(ca), true);
    let new = Candidate::new(Some(ca), true);
    let mut count = 0;
    for limit in [16384, 7] {
        let mut compare = |name: &str, mut peer: Peer, offered: bool, second: Option<bool>| {
            if offered {
                seed(&old, &cfg);
                seed(&new, &cfg);
            }
            let check_offer = |peer: &Peer| {
                assert_eq!(offered_ticket(&peer.writes[0]), offered, "{name}");
                if let Some(expected) = second {
                    let msg = peer.writes[1].strip_prefix(&[20, 3, 3, 0, 1, 1]).unwrap();
                    assert_eq!(offered_ticket(msg), expected, "{name}");
                }
            };
            let a = retry::observe(&old, &mut peer);
            check_offer(&peer);
            let b = retry::observe(&new, &mut peer);
            check_offer(&peer);
            assert_eq!(a.0, io::ErrorKind::InvalidData);
            assert_eq!(a.2, if second.is_some() { 2 } else { 1 });
            assert!(matches!(a.3.as_slice(), [21, 3, 3, 0, 2, 2, _]));
            assert_eq!(a, b, "{name} offered={offered} limit={limit}");
            count += 1;
        };
        for (name, msg) in cases() {
            for offered in [false, true] {
                compare(name, Peer::new(msg.clone(), vec![], limit), offered, None);
            }
        }
        for suite in [0x1301, 0x1302] {
            let first = hello(
                &[0; 32],
                true,
                suite,
                &[VERSION, &field(&P256.to_be_bytes())].concat(),
            );
            for (name, selection) in [("retry_zero", ZERO), ("retry_one", ONE)] {
                let last = hello(
                    &[0; 32],
                    false,
                    suite,
                    &[VERSION, selection, &share(P256, &[4])].concat(),
                );
                compare(
                    name,
                    Peer::new(first.clone(), last, limit),
                    true,
                    Some(suite == 0x1302),
                );
            }
        }
    }
    eprintln!("TLS 1.3 PSK selection: {count} comparisons");
}

// A failed handshake consumes its ticket. Prepare a separate client for
// each attempt, keeping both issuance and client destruction out of the
// measured region. Only the scripted transport is reused.
#[cfg(any(windows, all(target_os = "linux", target_arch = "x86_64")))]
pub(crate) fn measure(ca: &'static [u8]) {
    let cfg = issuer();
    let (n, attempts) = if cfg!(feature = "allocations") {
        (32, 32 + 3) // counter::compare warms up three calls
    } else {
        let pairs = std::env::args().nth(1).unwrap().parse::<usize>().unwrap();
        (1, pairs + 1) // one warmup, then one per pair
    };
    fn prepare<C: Client>(
        ca: &'static [u8],
        cfg: &Arc<ServerConfig>,
        count: usize,
        offered: bool,
    ) -> Vec<C> {
        (0..count)
            .map(|_| {
                let client = C::new(Some(ca), true);
                if offered {
                    seed(&client, cfg);
                }
                client
            })
            .collect()
    }
    let inputs = cases();
    for (name, case, offered) in [
        ("unsolicited", "zero", false),
        ("short", "short", false),
        ("duplicate", "duplicate", false),
        ("index", "one", true),
        ("hash", "hash", true),
    ] {
        let msg = &inputs.iter().find(|(id, _)| *id == case).unwrap().1;
        let mut a = Peer::new(msg.clone(), vec![], 16384);
        let mut b = Peer::new(msg.clone(), vec![], 16384);
        let old = prepare::<Reference>(ca, &cfg, attempts + 1, offered);
        let new = prepare::<Candidate>(ca, &cfg, attempts + 1, offered);
        let expected = retry::observe(&old[0], &mut a);
        assert_eq!(retry::observe(&new[0], &mut b), expected);
        assert_eq!(offered_ticket(&a.writes[0]), offered);
        assert_eq!(offered_ticket(&b.writes[0]), offered);
        let mut old = old[1..].iter();
        let mut new = new[1..].iter();
        bench::counter::compare(
            &format!("tls13_psk_{name}"),
            n,
            || {
                assert_eq!(
                    a.run(old.next().unwrap()).kind(),
                    io::ErrorKind::InvalidData
                )
            },
            || {
                assert_eq!(
                    b.run(new.next().unwrap()).kind(),
                    io::ErrorKind::InvalidData
                )
            },
        );
        assert_eq!((old.len(), new.len()), (0, 0));
    }
}
