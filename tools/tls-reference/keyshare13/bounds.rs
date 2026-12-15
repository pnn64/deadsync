//! Handshake header limits and fragmented input.
use super::*;
use ordering::{record, start};

fn message(n: usize) -> Vec<u8> {
    let mut msg = (n as u32).to_be_bytes().to_vec();
    msg[0] = 20;
    msg.resize(n + 4, 7);
    msg
}

fn frames(msg: &[u8], size: usize) -> Vec<u8> {
    msg.chunks(size).flat_map(record).collect()
}

const BIG: &[u8] = &[20, 1, 0, 0];

fn inputs(mut visit: impl FnMut(String, Vec<u8>)) {
    // Oversized declaration, but delivery of the containing record
    // determines whether framing or transport failure is reported first.
    for size in [5, 4092, 16384, 18431] {
        let mut wire = record(BIG);
        wire[3..5].copy_from_slice(&(size as u16).to_be_bytes());
        visit(format!("short_record_{size}"), wire.clone());
        wire.resize(5 + size, 7);
        visit(format!("complete_record_{size}"), wire);
    }
    for n in [0, 1, 2, 3] {
        let wire = if n == 0 {
            record(BIG)
        } else {
            [record(&BIG[..n]), record(&BIG[n..])].concat()
        };
        visit(format!("split{n}"), wire);
    }
    for n in [
        16380, 16381, 18427, 18428, 65506, 65507, 65510, 65511, 65512, 65515, 65530, 65531, 65532,
        65535,
    ] {
        let msg = message(n);
        visit(format!("len{n}"), frames(&msg, 16384));
        if n < 20000 {
            visit(format!("one{n}"), record(&msg));
        }
    }
    for k in [20, 21, 22, 23, 24] {
        let mut w = record(&[7; 16385]);
        w[0] = k;
        visit(format!("large{k}"), w);
    }
    for n in [0, 1, 2, 3, 4, 5, 8, 11, 12, 16, 20, 255] {
        let first = [n, 0, 0, 0];
        let both = [&first[..], BIG].concat();
        visit(format!("pair{n}"), record(&both));
        visit(
            format!("pair_split{n}"),
            [record(&both[..2]), record(&both[2..])].concat(),
        );
    }
    for n in [65510, 65511, 65512] {
        let mut msg = message(n);
        let mut w = frames(&msg, 16384);
        w.pop();
        visit(format!("eof{n}"), w);
        msg.splice(0..0, [0, 0, 0, 0]);
        visit(format!("prefix{n}"), frames(&msg, 16384));
    }
    for n in [4096, 8192, 12000, 16383, 16384] {
        visit(format!("chunks{n}"), frames(&message(65500), n));
    }
}

// A full receive buffer can stop a read partway through a flight. The client
// may then append an alert to the same write buffer as its own ClientHello.
fn observe(client: &impl Client, peer: &mut Peer, after: bool) -> (io::ErrorKind, String, Vec<u8>) {
    let err = peer.run(client);
    let mut replies = vec![];
    let mut hellos = 0;
    for bytes in &peer.writes {
        let mut data = &bytes[..];
        while !data.is_empty() {
            let len = 5 + usize::from(u16::from_be_bytes([data[3], data[4]]));
            let (msg, rest) = data.split_at(len);
            match msg[0] {
                20 => assert_eq!(msg, [20, 3, 3, 0, 1, 1]),
                22 => {
                    assert_eq!(msg[5], 1);
                    hellos += 1;
                }
                21 => replies.extend(msg),
                _ => panic!("unexpected content type"),
            }
            data = rest;
        }
    }
    assert_eq!(hellos, 1 + usize::from(after));
    if err.to_string() == "message buffer full" {
        let index = usize::from(after);
        let read = if peer.flight > index {
            peer.replies[index].len()
        } else {
            peer.offset
        };
        assert_eq!(read, 65535);
    }
    (err.kind(), err.to_string(), replies)
}

pub(crate) fn check(ca: &'static [u8]) {
    let old = Reference::new(Some(ca), false);
    let new = Candidate::new(Some(ca), false);
    let mut count = 0;
    inputs(|name, wire| {
        for after in [false, true] {
            for limit in [16384, 7] {
                let mut peer = start(after, wire.clone(), limit);
                let a = observe(&old, &mut peer, after);
                let b = observe(&new, &mut peer, after);
                assert_eq!(a, b, "{name} retry={after} limit={limit}");
                count += 1;
            }
        }
    });
    let mut post = 0;
    for legacy in [true, false] {
        use flight::Cipher::*;
        for cipher in [Aes128, Aes256, ChaCha] {
            let cfg = flight::protected_peer(legacy, cipher);
            let overhead = match (legacy, cipher) {
                (false, _) => 22,
                (true, ChaCha) => 21,
                (true, _) => 29,
            };
            let mut compare = |records: &[&[u8]], limit: usize, alert: bool| {
                let a = auth::observe_post(&old, &cfg, limit, records);
                let b = auth::observe_post(&new, &cfg, limit, records);
                assert_eq!(
                    a,
                    b,
                    "tls12={legacy} {cipher:?} limit={limit} records={}",
                    records.len()
                );
                assert_eq!(a.rejected_with_alert(), alert, "{a:?}");
                post += 1;
            };
            for limit in [16384, 7] {
                compare(&[BIG], limit, false);
                compare(&[&BIG[..2], &BIG[2..]], limit, false);
                compare(&[&[post::FINISHED, BIG].concat()], limit, false);
                compare(
                    &[&post::FINISHED[..3], &[&post::FINISHED[3..], BIG].concat()],
                    limit,
                    false,
                );
                for size in [16000, 16384] {
                    let nrecords = if size == 16000 { 5 } else { 4 };
                    let max = 65535 - 4 - nrecords * overhead;
                    for n in [max - 1, max, max + 1, max + 2] {
                        let msg = message(n);
                        let parts: Vec<_> = msg.chunks(size).collect();
                        assert_eq!(parts.len(), nrecords);
                        compare(&parts, limit, n <= max);
                    }
                }
            }
        }
    }
    eprintln!("Handshake bounds: {count} initial/retry, {post} protected comparisons");
}

#[cfg(any(windows, all(target_os = "linux", target_arch = "x86_64")))]
pub(crate) fn measure() {
    let old = Reference::new(None, false);
    let new = Candidate::new(None, false);
    for (name, wire) in [
        ("header", record(BIG)),
        ("split", [record(&BIG[..2]), record(&BIG[2..])].concat()),
        ("coalesced", record(&[post::FINISHED, BIG].concat())),
        ("maximum", frames(&message(65511), 16384)),
        ("overflow", frames(&message(65512), 16384)),
        ("fragmented", frames(&message(65500), 4096)),
    ] {
        let mut a = start(false, wire.clone(), 16384);
        let mut b = start(false, wire, 16384);
        let expected = observe(&old, &mut a, false);
        assert_eq!(observe(&new, &mut b, false), expected);
        bench::counter::compare(
            &format!("bounds_{name}"),
            if cfg!(feature = "allocations") { 32 } else { 4 },
            || assert_eq!(a.run(&old).kind(), io::ErrorKind::InvalidData),
            || assert_eq!(b.run(&new).kind(), io::ErrorKind::InvalidData),
        );
    }
}
