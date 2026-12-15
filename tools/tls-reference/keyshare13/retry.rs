//! TLS 1.3 cookies and negotiation across HelloRetryRequest.
use super::*;

const ID: &[u8] = &[0; 32];
const VERSION: &[u8] = &[0, 43, 0, 2, 3, 4];
const STOP: &[u8] = &[21, 3, 3, 0, 2, 2, 40];

fn cookie(bytes: &[u8]) -> Vec<u8> {
    let mut ext = vec![0, 44];
    ext.extend(((bytes.len() + 2) as u16).to_be_bytes());
    ext.extend((bytes.len() as u16).to_be_bytes());
    ext.extend(bytes);
    ext
}

fn request(fields: &[u8]) -> Vec<u8> {
    server_hello(ID, true, fields)
}

fn failures() -> Vec<(&'static str, Vec<u8>)> {
    let c = cookie(&[0x41]);
    let mut compressed = request(&c);
    compressed[78] = 1;
    let mut trailing = request(&c);
    trailing[80] -= 1;
    let mut extra_byte = request(&c);
    extra_byte[4] += 1;
    extra_byte[8] += 1;
    extra_byte.push(1);
    let mut cases = vec![
        ("empty_cookie", request(&cookie(&[]))),
        ("no_length", request(&[0, 44, 0, 0])),
        ("short_length", request(&[0, 44, 0, 1, 1])),
        ("short_value", request(&[0, 44, 0, 3, 0, 2, 1])),
        ("trailing_value", request(&[0, 44, 0, 4, 0, 1, 1, 2])),
        ("duplicate", request(&c.repeat(2))),
        (
            "duplicate_short",
            request(&[&c[..], &[0, 44, 0, 1]].concat()),
        ),
        ("no_version", hello(ID, true, 0x1301, &c)),
        (
            "tls12_version",
            hello(ID, true, 0x1301, &[&[0, 43, 0, 2, 3, 3][..], &c].concat()),
        ),
        ("short_version", hello(ID, true, 0x1301, &[0, 43, 0, 1, 3])),
        (
            "long_version",
            hello(ID, true, 0x1301, &[0, 43, 0, 3, 3, 4, 0]),
        ),
        ("duplicate_version", request(VERSION)),
        ("unknown", request(&[0xfa, 0xfa, 0, 0])),
        ("alpn", request(&[0, 16, 0, 0])),
        ("ech", request(&[&c[..], &[0xfe, 0x0d, 0, 0]].concat())),
        ("wrong_session", server_hello(&[], true, &c)),
        ("long_session", server_hello(&[0; 33], true, &c)),
        (
            "unknown_suite",
            hello(ID, true, 0xfefe, &[VERSION, &c].concat()),
        ),
        ("compression", compressed),
        ("trailing", trailing),
        ("extra_byte", extra_byte),
        ("short_kind", request(&[0])),
        (
            "unknown_no_version",
            hello(ID, true, 0x1301, &[0, 16, 0, 0]),
        ),
        ("empty_version", hello(ID, true, 0x1301, &[0, 43, 0, 0])),
        ("ech_no_cookie", request(&[0xfe, 0x0d, 0, 0])),
        (
            "unknown_group",
            request(&[&c[..], &field(&[0xff, 0xff])].concat()),
        ),
        ("wrong_session_empty", server_hello(&[], true, &cookie(&[]))),
        ("wrong_session_no_change", server_hello(&[], true, &[])),
    ];
    let mut extra = request(&c);
    extra.extend([2, 0, 0, 0]);
    extra[4] += 4;
    cases.push(("coalesced", extra));
    cases
}

pub(super) fn observe(
    client: &impl Client,
    peer: &mut Peer,
) -> (io::ErrorKind, String, usize, Vec<u8>) {
    let err = peer.run(client);
    (
        err.kind(),
        err.to_string(),
        peer.flight,
        peer.writes[peer.flight].clone(),
    )
}

pub(super) fn message(mut records: &[u8]) -> Vec<u8> {
    let mut out = vec![];
    while !records.is_empty() {
        assert_eq!(records[0], 22);
        let n = usize::from(u16::from_be_bytes([records[3], records[4]]));
        assert!((1..=16384).contains(&n));
        out.extend(&records[5..5 + n]);
        records = &records[5 + n..];
    }
    assert_eq!(out[0], 1);
    assert_eq!(
        out.len(),
        4 + u32::from_be_bytes([0, out[1], out[2], out[3]]) as usize
    );
    out
}

fn vector<'a>(input: &mut &'a [u8]) -> &'a [u8] {
    let n = usize::from(u16::from_be_bytes([input[0], input[1]]));
    let (value, rest) = input[2..].split_at(n);
    *input = rest;
    value
}

pub(super) fn extensions(msg: &[u8]) -> Vec<(u16, &[u8])> {
    let mut tail = &msg[39 + usize::from(msg[38])..];
    vector(&mut tail);
    tail = &tail[1 + usize::from(tail[0])..];
    let mut fields = vector(&mut tail);
    assert!(tail.is_empty());
    let mut result = vec![];
    while !fields.is_empty() {
        let kind = u16::from_be_bytes([fields[0], fields[1]]);
        fields = &fields[2..];
        result.push((kind, vector(&mut fields)));
    }
    result
}

fn check_echo(peer: &Peer, expected: &[u8], group: Option<u16>) {
    let first = message(&peer.writes[0]);
    let second = message(peer.writes[1].strip_prefix(&[20, 3, 3, 0, 1, 1]).unwrap());
    // The second ClientHello keeps the first random and session ID.
    assert_eq!(&first[4..71], &second[4..71]);
    let before = extensions(&first);
    let mut after = extensions(&second);
    let pos = after.iter().position(|(id, _)| *id == 44).unwrap();
    assert_eq!(after.remove(pos).1, &expected[4..]);
    assert_eq!(before.len(), after.len());
    for ((a, old), (b, new)) in before.into_iter().zip(after) {
        assert_eq!(a, b);
        if a == 51
            && let Some(group) = group
        {
            let mut list = new;
            let mut share = vector(&mut list);
            assert!(list.is_empty());
            assert_eq!(share[..2], group.to_be_bytes());
            share = &share[2..];
            let key = vector(&mut share);
            assert_eq!(
                key.len(),
                match group {
                    X25519 => 32,
                    P256 => 65,
                    P384 => 97,
                    HYBRID => 1216,
                    _ => unreachable!(),
                }
            );
            // A group request replaces the old share, even when accompanied
            // by a cookie and naming one of the original groups.
            let mut original = old;
            let mut entries = vector(&mut original);
            while !entries.is_empty() {
                let id = u16::from_be_bytes([entries[0], entries[1]]);
                entries = &entries[2..];
                let prior = vector(&mut entries);
                if id == group {
                    assert_ne!(key, prior);
                }
            }
            assert!(share.is_empty());
        } else {
            assert_eq!(old, new, "extension {a}");
        }
    }
}

// Interrupt a large second hello inside the CCS, record headers, and body.
// Each retry must continue the original byte stream, including its cookie.
fn interrupted_cookie(client: &impl Client, group: Option<u16>) {
    struct Pausing<'a>(Peer, &'a [usize]);
    impl Read for Pausing<'_> {
        fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
            self.0.read(out)
        }
    }
    impl Write for Pausing<'_> {
        fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
            if self.0.flight == 1
                && let Some((&stop, rest)) = self.1.split_first()
            {
                let left = stop - self.0.writes[1].len();
                if left == 0 {
                    self.1 = rest;
                    return Err(io::ErrorKind::TimedOut.into());
                }
                return self.0.write(&bytes[..bytes.len().min(left)]);
            }
            self.0.write(bytes)
        }
        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }
    let c = cookie(&[0x41; 32768]);
    let mut ext = c.clone();
    if let Some(g) = group {
        ext.extend(field(&g.to_be_bytes()));
    }
    let stops = [3, 6, 9, 12, 16395, 16398, 32787];
    let mut peer = Pausing(Peer::new(request(&ext), STOP.to_vec(), 16384), &stops);
    let mut stream = client.open("localhost", &mut peer).unwrap();
    for _ in stops {
        assert_eq!(stream.flush().unwrap_err().kind(), io::ErrorKind::TimedOut);
    }
    assert_eq!(
        stream.flush().unwrap_err().to_string(),
        "received fatal alert: HandshakeFailure"
    );
    drop(stream);
    check_echo(&peer.0, &c, group);
}

#[cfg_attr(test, test)]
pub(crate) fn check() {
    let old = Reference::new(None, false);
    let new = Candidate::new(None, false);
    let mut count = 0;
    let mut compare = |case: &str, first, second, expected| {
        let mut peer = Peer::new(first, second, 16384);
        for limit in [16384, 7] {
            peer.limit = limit;
            let a = observe(&old, &mut peer);
            let b = observe(&new, &mut peer);
            assert_eq!(a.0, io::ErrorKind::InvalidData);
            assert_eq!(a.2, expected, "{case} {a:?}");
            assert!(
                matches!(a.3.as_slice(), [21, 3, 3, 0, 2, 2, _]),
                "{case} {a:?}"
            );
            assert_eq!(a, b, "{case} limit={limit}");
            count += 1;
        }
    };
    for (name, first) in failures() {
        compare(name, first, STOP.to_vec(), 1);
    }
    for suite in [0x1302, 0x1303, 0xfefe, 0xc02f] {
        compare(
            &format!("changed_{suite:x}"),
            request(&cookie(&[1])),
            hello(ID, false, suite, VERSION),
            2,
        );
    }
    for (name, suite, fields) in [
        ("after_no_version", 0x1301, &[][..]),
        ("after_tls12", 0xc02f, &[]),
        ("after_v12ext", 0x1301, &[0, 43, 0, 2, 3, 3]),
        ("after_old", 0x1301, &[0, 43, 0, 2, 3, 2]),
        ("after_short", 0x1302, &[0, 43, 0, 1, 3]),
    ] {
        compare(
            name,
            request(&cookie(&[1])),
            hello(ID, false, suite, fields),
            2,
        );
    }
    for len in [1, 257, 2048, 16384, 32768] {
        let c = cookie(&(0..len).map(|i| i as u8).collect::<Vec<_>>());
        for group in [None, Some(X25519), Some(P256), Some(P384), Some(HYBRID)] {
            let mut ext = c.clone();
            if let Some(g) = group {
                ext.extend(field(&g.to_be_bytes()));
            }
            for limit in [16384, 7] {
                let mut peer = Peer::new(request(&ext), STOP.to_vec(), limit);
                let a = observe(&old, &mut peer);
                assert_eq!(a.2, 2, "{len} {group:?} {a:?}");
                check_echo(&peer, &c, group);
                let b = observe(&new, &mut peer);
                assert_eq!(a, b, "cookie len={len} group={group:?} limit={limit}");
                check_echo(&peer, &c, group);
                count += 1;
            }
        }
    }
    for group in [None, Some(X25519), Some(P384)] {
        interrupted_cookie(&old, group);
        interrupted_cookie(&new, group);
        count += 1;
    }
    assert_eq!(count, 129);
    eprintln!("{count} retry comparisons passed");
}

// Reuse the peer buffers after warmup. The scripted fatal alert stops
// successful retries directly after the client sends its second hello.
#[cfg(any(windows, all(target_os = "linux", target_arch = "x86_64")))]
pub(crate) fn measure() {
    let old = Reference::new(None, false);
    let new = Candidate::new(None, false);
    let c = cookie(&[0x41; 120]);
    let with_group = |g: u16| request(&[c.as_slice(), &field(&g.to_be_bytes())].concat());
    for (name, first, second) in [
        ("cookie", request(&c), STOP.to_vec()),
        ("large", request(&cookie(&[0x41; 32768])), STOP.to_vec()),
        ("x25519", with_group(X25519), STOP.to_vec()),
        ("p256", with_group(P256), STOP.to_vec()),
        ("p384", with_group(P384), STOP.to_vec()),
        ("hybrid", with_group(HYBRID), STOP.to_vec()),
        ("empty", request(&cookie(&[])), STOP.to_vec()),
        ("suite", request(&c), hello(ID, false, 0x1302, VERSION)),
    ] {
        let mut a = Peer::new(first.clone(), second.clone(), 16384);
        let mut b = Peer::new(first, second, 16384);
        let expected = observe(&old, &mut a);
        assert_eq!(observe(&new, &mut b), expected);
        assert_eq!(expected.2, if name == "empty" { 1 } else { 2 });
        bench::counter::compare(
            &format!("tls13_retry_{name}"),
            if cfg!(feature = "allocations") { 32 } else { 4 },
            || assert_eq!(a.run(&old).kind(), io::ErrorKind::InvalidData),
            || assert_eq!(b.run(&new).kind(), io::ErrorKind::InvalidData),
        );
    }
}

// OpenSSL 3.2.4 s_server -stateless closes on the compatibility CCS
// before ClientHello 2. Remove only that record in this fixture. The
// scripted tests above require the unmodified clients to emit it.
struct Stateless(TcpStream, Vec<u8>);
impl Read for Stateless {
    fn read(&mut self, data: &mut [u8]) -> io::Result<usize> {
        self.0.read(data)
    }
}
impl Write for Stateless {
    fn write(&mut self, data: &[u8]) -> io::Result<usize> {
        self.1.extend(data);
        self.0
            .write_all(data.strip_prefix(&[20, 3, 3, 0, 1, 1]).unwrap_or(data))?;
        Ok(data.len())
    }
    fn flush(&mut self) -> io::Result<()> {
        self.0.flush()
    }
}

// OpenSSL's stateless server requires the second ClientHello to carry a
// valid cookie. The runner checks both application writes at the server.
pub(crate) fn stateless(ca: &'static [u8], side: &str, port: u16) {
    let dial = || {
        let start = std::time::Instant::now();
        loop {
            match TcpStream::connect((std::net::Ipv4Addr::LOCALHOST, port)) {
                Ok(tcp) => return Stateless(socket(tcp), vec![]),
                Err(e)
                    if e.kind() == io::ErrorKind::ConnectionRefused && start.elapsed() < LIMIT =>
                {
                    std::thread::sleep(Duration::from_millis(10))
                }
                Err(e) => panic!("OpenSSL connection failed: {e}"),
            }
        }
    };
    let mut wire = dial();
    fn send(client: impl Client, wire: &mut Stateless) {
        let mut stream = client.open("localhost", wire).unwrap();
        stream.write_all(b"retry").unwrap();
        stream.flush().unwrap();
    }
    match side {
        "reference" => send(Reference::new(Some(ca), false), &mut wire),
        "native" => send(Candidate::new(Some(ca), false), &mut wire),
        _ => panic!("unexpected adapter"),
    }
    let record_len = |data: &[u8]| 5 + usize::from(u16::from_be_bytes([data[3], data[4]]));
    let second = wire.1[record_len(&wire.1)..]
        .strip_prefix(&[20, 3, 3, 0, 1, 1])
        .unwrap();
    let msg = message(&second[..record_len(second)]);
    assert!(
        extensions(&msg)
            .iter()
            .any(|(id, data)| *id == 44 && data.len() > 2)
    );
    eprintln!("{side} completed the TLS 1.3 cookie retry");
}
