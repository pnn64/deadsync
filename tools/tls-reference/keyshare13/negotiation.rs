//! Ordinary TLS 1.2 and 1.3 ServerHello framing and negotiation.
use super::*;

const VERSION: &[u8] = &[0, 43, 0, 2, 3, 4];

fn resize(mut wire: Vec<u8>, n: usize) -> Vec<u8> {
    wire.resize(n, 0);
    wire[3..5].copy_from_slice(&((n - 5) as u16).to_be_bytes());
    wire[7..9].copy_from_slice(&((n - 9) as u16).to_be_bytes());
    wire
}

fn cases() -> Vec<(&'static str, Vec<u8>)> {
    let v12 = |ext: &[u8]| hello(&[], false, 0xc02f, ext);
    let v13 = |ext: &[u8]| server_hello(&[], false, ext);
    let with = |mut msg: Vec<u8>, at: usize, byte: u8| {
        msg[at] = byte;
        msg
    };
    let mut sentinel = v12(&[]);
    sentinel[35..43].copy_from_slice(b"DOWNGRD\x01");
    let mut cases = vec![
        ("downgrade", sentinel),
        ("echo", hello(&[0; 32], false, 0xc02f, &[])),
        ("long_id", hello(&[0; 33], false, 0xc02f, &[])),
        ("short_long_id", with(resize(v12(&[]), 44), 43, 33)),
        ("legacy12", with(v12(&[]), 10, 2)),
        ("legacy13", with(v13(&[]), 10, 1)),
        ("unknown_suite", hello(&[], false, 0xfefe, VERSION)),
        ("scsv", hello(&[], false, 0xff, &[])),
        ("version12", v12(&[0, 43, 0, 2, 3, 3])),
        ("suite12", v12(VERSION)),
        ("suite13", hello(&[], false, 0x1302, &[])),
        ("no_list", resize(hello(&[], false, 0x1302, &[]), 47)),
        ("trailing12", resize(v12(&[]), 50)),
        ("trailing13", resize(v13(&[]), 56)),
        ("compression12", with(v12(&[]), 46, 1)),
        ("compression13", with(v13(&[]), 46, 1)),
        ("both", with(with(v13(&[]), 46, 1), 10, 2)),
        ("bad_length", with(v12(&[0, 43, 0, 1, 3]), 46, 1)),
        ("unknown12", v12(&[0xfa, 0xfa, 0, 0])),
        ("unknown13", v13(&[0xfa, 0xfa, 0, 0])),
        ("unknown_dup", v13(&[0xfa, 0xfa, 0, 0].repeat(2))),
        ("unknown_bad_next", v13(&[0xfa, 0xfa, 0, 0, 0, 51, 0, 1, 3])),
        ("point_missing", v12(&[0, 11, 0, 0])),
        ("point_empty", v12(&[0, 11, 0, 1, 0])),
        ("point_short", v12(&[0, 11, 0, 2, 2, 0])),
        ("point_long", v12(&[0, 11, 0, 3, 1, 0, 1])),
        ("point_format", v12(&[0, 11, 0, 2, 1, 1])),
        ("point_format13", v13(&[0, 11, 0, 2, 1, 1])),
        ("reneg_missing", v12(&[0xff, 1, 0, 0])),
        ("reneg_short", v12(&[0xff, 1, 0, 1, 1])),
        ("reneg_long", v12(&[0xff, 1, 0, 2, 0, 0])),
        ("alpn", v13(&[0, 16, 0, 5, 0, 3, 2, 104, 50])),
        ("unoffered", v13(&[0, 42, 0, 0])),
        ("compression_trailing", with(v12(&[0, 5, 0, 1, 0]), 46, 1)),
    ];
    for (name, field) in [
        ("sni", &[0, 0, 0, 0][..]),
        ("status", &[0, 5, 0, 0]),
        ("formats", &[0, 11, 0, 2, 1, 0]),
        ("ems", &[0, 23, 0, 0]),
        ("ticket", &[0, 35, 0, 0]),
        ("reneg", &[0xff, 1, 0, 1, 0]),
        ("groups", &[0, 10, 0, 0]),
        ("signatures", &[0, 13, 0, 0]),
        ("modes", &[0, 45, 0, 0]),
    ] {
        cases.push((name, v13(field)));
        cases.push((name, v13(&[field, &share(HYBRID, &[1])].concat())));
    }
    for kind in [0u8, 5, 23, 35, 42] {
        cases.push(("empty_ack", v13(&[0, kind, 0, 1, 1])));
    }
    for kind in [19u8, 20, 58] {
        cases.push(("value_missing", v13(&[0, kind, 0, 0])));
        cases.push(("value_trailing", v13(&[0, kind, 0, 2, 1, 1])));
        cases.push(("value", v13(&[0, kind, 0, 1, 1])));
    }
    let mut many = Vec::new();
    for kind in 0x8000u16..0x8200 {
        many.extend(kind.to_be_bytes());
        many.extend([0, 0]);
    }
    cases.push(("many", v13(&many)));
    many.extend([0x80, 0, 0, 0]);
    cases.push(("many_duplicate", v13(&many)));
    cases.push((
        "many_duplicate_low",
        v13(&[0, 64, 0, 0, 255, 255, 0, 0, 0, 43, 0, 2, 3, 4]),
    ));
    cases
}

fn offers_ticket(peer: &Peer) -> bool {
    retry::extensions(&retry::message(&peer.writes[0]))
        .iter()
        .any(|(id, _)| *id == 35)
}

#[cfg_attr(test, test)]
pub(crate) fn check() {
    let mut count = 0;
    for resume in [false, true] {
        let old = Reference::new(None, resume);
        let new = Candidate::new(None, resume);
        for limit in [16384, 7] {
            let mut compare = |name: &str, input: Vec<u8>| {
                let mut peer = Peer::new(input, vec![], limit);
                let a = retry::observe(&old, &mut peer);
                assert_eq!(offers_ticket(&peer), resume);
                let b = retry::observe(&new, &mut peer);
                assert_eq!(offers_ticket(&peer), resume);
                assert_eq!(a.0, io::ErrorKind::InvalidData, "{name}");
                assert_eq!(a.2, 1, "{name}");
                assert!(matches!(a.3.as_slice(), [21, 3, 3, 0, 2, 2, _]), "{name}");
                assert_eq!(a, b, "{name} resume={resume} limit={limit}");
                count += 1;
            };
            let complete = server_hello(&[0; 32], false, &[]);
            for n in 9..complete.len() {
                compare(&format!("cut{n}"), resize(complete.clone(), n));
            }
            for (name, input) in cases() {
                compare(name, input);
            }
        }
    }
    eprintln!("ServerHello negotiation: {count} comparisons");
}

#[cfg(any(windows, all(target_os = "linux", target_arch = "x86_64")))]
pub(crate) fn measure() {
    let old = Reference::new(None, false);
    let new = Candidate::new(None, false);
    let inputs = cases();
    for name in [
        "downgrade",
        "echo",
        "point_format",
        "suite12",
        "sni",
        "many_duplicate",
    ] {
        let msg = &inputs.iter().find(|(id, _)| *id == name).unwrap().1;
        let mut a = Peer::new(msg.clone(), vec![], 16384);
        let mut b = Peer::new(msg.clone(), vec![], 16384);
        let expected = retry::observe(&old, &mut a);
        assert_eq!(retry::observe(&new, &mut b), expected);
        bench::counter::compare(
            &format!("hello_{name}"),
            if cfg!(feature = "allocations") { 32 } else { 4 },
            || assert_eq!(a.run(&old).kind(), io::ErrorKind::InvalidData),
            || assert_eq!(b.run(&new).kind(), io::ErrorKind::InvalidData),
        );
    }
}
