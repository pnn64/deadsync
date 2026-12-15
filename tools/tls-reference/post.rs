//! Encrypted handshake messages sent on an established connection.
use super::*;

pub(super) fn cases() -> Vec<(&'static str, Vec<u8>)> {
    let mut inputs = vec![];
    for (name, kind, payload) in [
        ("request", 0, &[][..]),
        ("request_data", 0, &[1]),
        ("client", 1, &[]),
        ("server", 2, &[]),
        ("verify_request", 3, &[]),
        ("ticket", 4, &[0, 0, 0, 30, 0, 0]),
        ("empty_ticket", 4, &[]),
        ("end_early", 5, &[]),
        ("retry", 6, &[]),
        ("extensions", 8, &[0, 0]),
        ("certificate", 11, &[0, 0, 0]),
        ("certificate13", 11, &[0, 0, 0, 0]),
        ("exchange", 12, &[1]),
        ("request_cert", 13, &[]),
        ("cert_request13", 13, &[0, 0, 0]),
        ("done", 14, &[]),
        ("done_data", 14, &[0]),
        ("verify", 15, &[]),
        ("client_exchange", 16, &[]),
        ("finished", 20, &[1; 12]),
        ("empty_finished", 20, &[]),
        ("url", 21, &[]),
        ("status", 22, &[]),
        ("bad_update", 24, &[2]),
        ("short_update", 24, &[]),
        ("long_update", 24, &[1, 2]),
        ("context_cert", 11, &[1, 9, 0, 0, 0]),
        ("context_request", 13, &[1, 9, 0, 0]),
        (
            "request_bad_scheme",
            13,
            &[0, 0, 8, 0, 13, 0, 4, 0, 2, 2, 1],
        ),
        ("certificate_short", 11, &[]),
        ("short_finished", 20, &[1]),
        ("ticket13", 4, &[0, 0, 0, 30, 0, 0, 0, 1, 0, 0, 1, 9, 0, 0]),
        ("compressed", 25, &[]),
        ("message_hash", 254, &[]),
        ("unknown", 250, &[7]),
        ("unknown_low", 7, &[]),
    ] {
        let mut msg = vec![kind, 0, 0, payload.len() as u8];
        msg.extend(payload);
        inputs.push((name, msg));
    }
    inputs
}

pub(super) const FINISHED: &[u8] = &[20, 0, 0, 12, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12];
pub(super) const SHORT: &[u8] = &[11, 0, 0, 0];

pub(super) fn check(ca: &'static [u8]) {
    let mut count = 0;
    for legacy in [true, false] {
        for cipher in [
            flight::Cipher::Aes128,
            flight::Cipher::Aes256,
            flight::Cipher::ChaCha,
        ] {
            let cfg = flight::protected_peer(legacy, cipher);
            let old = Reference::new(Some(ca), false);
            let new = Candidate::new(Some(ca), false);
            let mut check = |name: &str, records: &[&[u8]], limit: usize, ok: bool| {
                let a = auth::observe_post(&old, &cfg, limit, records);
                let b = auth::observe_post(&new, &cfg, limit, records);
                assert_eq!(a, b, "{name} tls12={legacy} {cipher:?} limit={limit}");
                if ok {
                    assert!(a.succeeded(), "{name} {a:?}");
                } else {
                    assert!(a.rejected_with_alert(), "{name} {a:?}");
                }
                count += 1;
            };
            for (name, msg) in cases() {
                let ok = if legacy {
                    msg[0] == 0
                } else {
                    name == "ticket13"
                };
                check(name, &[&msg], 16384, ok);
                if matches!(cipher, flight::Cipher::Aes128) {
                    check(name, &[&msg], 7, ok);
                }
            }
            for split in 1..FINISHED.len() {
                check(
                    "split_finished",
                    &[&FINISHED[..split], &FINISHED[split..]],
                    7,
                    false,
                );
            }
            check(
                "bytewise",
                &FINISHED.chunks(1).collect::<Vec<_>>(),
                16384,
                false,
            );
            check("coalesced", &[&[FINISHED, SHORT].concat()], 7, false);
            check("short_first", &[&[SHORT, FINISHED].concat()], 16384, false);
            if legacy {
                check("split_hello_request", &[&[0], &[0, 0, 0]], 7, true);
            } else {
                let ticket: &[u8] = &[4, 0, 0, 14, 0, 0, 0, 30, 0, 0, 0, 1, 0, 0, 1, 9, 0, 0];
                check("pair", &[&[ticket, ticket].concat()], 7, true);
                check("after_ticket", &[&[ticket, FINISHED].concat()], 7, false);
                check(
                    "after_split",
                    &[&ticket[..3], &[&ticket[3..], SHORT].concat()],
                    7,
                    false,
                );
                check(
                    "update_with_pending",
                    &[&[&[24, 0, 0, 1, 0][..], FINISHED].concat()],
                    7,
                    false,
                );
            }
        }
    }
    eprintln!("Encrypted post-handshake: {count} comparisons");
}
