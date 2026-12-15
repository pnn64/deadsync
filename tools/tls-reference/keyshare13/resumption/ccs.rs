//! TLS 1.2 record ordering around ChangeCipherSpec.
use super::*;

const CCS: &[u8] = &[20, 3, 3, 0, 1, 1];
const TICKET: &[u8] = &[4, 0, 0, 6, 0, 0, 0, 30, 0, 0];
const DONE: &[u8] = &[14, 0, 0, 0];
const FINISHED: &[u8] = &[20, 0, 0, 12, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0];

pub(super) fn cases(suite: u16) -> Vec<(&'static str, Vec<u8>)> {
    let mut inputs = Vec::new();
    let plain = hello(&[0; 32], false, suite, &[0, 23, 0, 0]);
    let ticket = hello(&[0; 32], false, suite, &[0, 23, 0, 0, 0, 35, 0, 0]);
    let mut add = |name, prefix: &[u8], data: &[u8]| inputs.push((name, [prefix, data].concat()));
    for (name, data) in [
        ("empty", &[20, 3, 3, 0, 0][..]),
        ("zero", &[20, 3, 3, 0, 1, 0]),
        ("two", &[20, 3, 3, 0, 1, 2]),
        ("long", &[20, 3, 3, 0, 2, 1, 1]),
        ("long_zero", &[20, 3, 3, 0, 2, 0, 1]),
        ("application", &[23, 3, 3, 0, 1, 9]),
        ("empty_application", &[23, 3, 3, 0, 0]),
        ("heartbeat", &[24, 3, 3, 0, 1, 0]),
        ("fatal", &[21, 3, 3, 0, 2, 2, 40]),
        ("warning", &[21, 3, 3, 0, 2, 1, 90, 20, 3, 3, 0, 1, 2]),
        ("duplicate", &[20, 3, 3, 0, 1, 1, 20, 3, 3, 0, 1, 1]),
        ("second_invalid", &[20, 3, 3, 0, 1, 1, 20, 3, 3, 0, 1, 0]),
    ] {
        add(name, &plain, data);
    }
    add("wrong_ticket", &ticket, &record(FINISHED));
    add("early", &ticket, CCS);
    for (name, msg) in [
        ("done", DONE),
        ("finished", FINISHED),
        ("ticket", TICKET),
        ("bad_ticket", &[4, 0, 0, 1, 0]),
        ("request", &[0, 0, 0, 0]),
        ("unknown", &[0xfa, 0, 0, 0]),
        ("bad_done", &[14, 0, 0, 1, 1]),
        ("empty_cert", &[11, 0, 0, 3, 0, 0, 0]),
        ("short_cert", &[11, 0, 0, 0]),
        ("invalid", &[254, 0, 0, 0]),
        ("update", &[24, 0, 0, 1, 0]),
        ("hello_retry", &[6, 0, 0, 0]),
        ("status", &[22, 0, 0, 0]),
        ("key_exchange", &[12, 0, 0, 0]),
        ("cert_request", &[13, 0, 0, 0]),
        ("cert_verify", &[15, 0, 0, 0]),
        ("encrypted_extensions", &[8, 0, 0, 0]),
        ("end_early", &[5, 0, 0, 0]),
        ("update_short", &[24, 0, 0, 0]),
        ("update_trailing", &[24, 0, 0, 2, 1, 1]),
        ("early_data", &[5, 0, 0, 1, 1]),
        ("unknown_small", &[7, 0, 0, 0]),
        ("unknown_url", &[21, 0, 0, 0]),
        ("compressed", &[25, 0, 0, 0]),
        ("verify", &[3, 0, 0, 0]),
        ("request_data", &[0, 0, 0, 1, 9]),
        ("hello_short", &[2, 0, 0, 2, 3, 3]),
        ("client_short", &[1, 0, 0, 2, 3, 3]),
        ("client_share", &[16, 0, 0, 0]),
        ("bad_ee", &[8, 0, 0, 2, 0, 1]),
        ("empty_finished", &[20, 0, 0, 0]),
        ("message", &[255, 0, 0, 0]),
        ("compressed_short", &[25, 0, 0, 4, 0, 1, 0, 1]),
        ("compressed_empty", &[25, 0, 0, 8, 0, 1, 0, 0, 1, 0, 0, 0]),
        ("compressed_body", &[25, 0, 0, 9, 0, 1, 0, 0, 1, 0, 0, 1, 7]),
        ("hello", &[2, 0, 0, 0]),
        ("client_hello", &[1, 0, 0, 0]),
    ] {
        for prefix in [&plain, &ticket] {
            if prefix == &ticket && msg == TICKET {
                continue;
            }
            add(name, prefix, &record(msg));
        }
    }
    for prefix in [&plain, &ticket] {
        add(
            "partial",
            prefix,
            &[record(&DONE[..2]), CCS.to_vec()].concat(),
        );
        add(
            "interleave",
            prefix,
            &[record(&DONE[..2]), vec![21, 3, 3, 0, 2, 2, 40]].concat(),
        );
        add(
            "split",
            prefix,
            &[record(&DONE[..2]), record(&DONE[2..])].concat(),
        );
        add("coalesced", &[], &record(&[&prefix[5..], DONE].concat()));
    }
    for split in 1..FINISHED.len() {
        let chunks = [record(&FINISHED[..split]), record(&FINISHED[split..])].concat();
        add("split_finished", &plain, &chunks);
        add("split_finished", &ticket, &chunks);
    }
    add("two_tickets", &ticket, &record(&[TICKET, TICKET].concat()));
    add("renew_done", &ticket, &record(&[TICKET, DONE].concat()));
    add(
        "renew_partial",
        &ticket,
        &[record(&[TICKET, &DONE[..1]].concat()), CCS.to_vec()].concat(),
    );
    add(
        "renew_app",
        &ticket,
        &[record(TICKET), vec![23, 3, 3, 0, 1, 0]].concat(),
    );
    let mut client = vec![1, 0, 0, 34, 3, 3];
    client.extend([3; 32]);
    for byte in [0, 0, 2, 0xc0, 0x2f, 1, 0, 0, 0] {
        add("client_prefix", &ticket, &record(&client));
        client.push(byte);
        client[3] += 1;
    }
    add("full_client", &ticket, &record(&client));
    add("full_server", &ticket, &plain);
    inputs
}

pub(crate) fn check(ca: &'static [u8]) {
    let mut count = 0;
    for cfg in [server(&version::TLS12), issuer()] {
        let old = Reference::new(Some(ca), true);
        let new = Candidate::new(Some(ca), true);
        let suite = connect(&old, &cfg, Full);
        assert_eq!(connect(&new, &cfg, Full), suite);
        for (i, (name, msg)) in cases(suite).into_iter().enumerate() {
            for limit in [16384, 7] {
                let mut peer = Peer::new(msg.clone(), vec![], limit);
                let a = retry::observe(&old, &mut peer);
                let b = retry::observe(&new, &mut peer);
                assert_eq!(a, b, "{i} {name} limit={limit}");
                assert_eq!(a.0, io::ErrorKind::InvalidData);
                assert_eq!(a.2, 1);
                assert!(matches!(a.3.as_slice(), [] | [21, 3, 3, 0, 2, 2, 10 | 50]));
                count += 1;
            }
        }
        assert_eq!(connect(&old, &cfg, Resumed), suite);
        assert_eq!(connect(&new, &cfg, Resumed), suite);
    }
    let cfg = issuer();
    for (name, data) in [
        ("zero", vec![20, 3, 3, 0, 1, 0]),
        ("long", vec![20, 3, 3, 0, 2, 1, 1]),
        ("application", vec![23, 3, 3, 0, 1, 9]),
        ("early_finished", record(FINISHED)),
        ("extra_ticket", record(TICKET)),
        ("split", [record(&DONE[..2]), record(&DONE[2..])].concat()),
        ("short_ticket", record(&[4, 0, 0, 1, 0])),
        ("duplicate", [CCS, CCS].concat()),
    ] {
        for kind in [Full, Resumed] {
            for limit in [16384, 7] {
                let old = Reference::new(Some(ca), true);
                let new = Candidate::new(Some(ca), true);
                if kind == Resumed {
                    connect(&old, &cfg, Full);
                    connect(&new, &cfg, Full);
                }
                let a = auth::observe_ccs(&old, &cfg, limit, &data);
                let b = auth::observe_ccs(&new, &cfg, limit, &data);
                assert_eq!(a, b, "{name} {kind:?} limit={limit}");
                assert_eq!(a.1, Some(kind));
                assert!(a.0.rejected_with_alert(), "{name} {a:?}");
                connect(&old, &cfg, kind);
                connect(&new, &cfg, kind);
                count += 1;
            }
        }
    }
    eprintln!("TLS 1.2 ChangeCipherSpec: {count} comparisons");
}
