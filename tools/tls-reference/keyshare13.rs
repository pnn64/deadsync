//! Compare TLS 1.3 server key shares before handshake traffic keys exist.
use super::*;
use std::io;
pub(super) mod bounds;
pub(super) mod misplaced;
pub(super) mod negotiation;
pub(super) mod ordering;
pub(super) mod resumption;
pub(super) mod retry;
pub(super) mod selection;
pub(super) mod suites;

const HYBRID: u16 = 0x11ec;
const P384: u16 = 24;
const X25519: u16 = 29;
const P256: u16 = 23;

fn field(data: &[u8]) -> Vec<u8> {
    let mut out = vec![0, 51];
    out.extend((data.len() as u16).to_be_bytes());
    out.extend(data);
    out
}

fn share(group: u16, key: &[u8]) -> Vec<u8> {
    let mut data = group.to_be_bytes().to_vec();
    data.extend((key.len() as u16).to_be_bytes());
    data.extend(key);
    field(&data)
}

fn server_hello(session: &[u8], retry: bool, fields: &[u8]) -> Vec<u8> {
    hello(
        session,
        retry,
        0x1301,
        &[&[0, 43, 0, 2, 3, 4], fields].concat(),
    )
}

fn hello(session: &[u8], retry: bool, suite: u16, fields: &[u8]) -> Vec<u8> {
    let mut body = vec![3, 3];
    body.extend(if retry {
        deadlib_hash::Sha256::digest(b"HelloRetryRequest")
    } else {
        [7; 32]
    });
    body.push(session.len() as u8);
    body.extend(session);
    body.extend(suite.to_be_bytes());
    body.push(0);
    body.extend((fields.len() as u16).to_be_bytes());
    body.extend(fields);
    let mut msg = vec![2, 0];
    msg.extend((body.len() as u16).to_be_bytes());
    msg.extend(body);
    let mut wire = vec![];
    for chunk in msg.chunks(16384) {
        wire.extend([22, 3, 3]);
        wire.extend((chunk.len() as u16).to_be_bytes());
        wire.extend(chunk);
    }
    wire
}

// Echo the fresh ClientHello session ID. An optional first flight requests
// a specific group, so the second flight exercises a different set of keys.
struct Peer {
    replies: [Vec<u8>; 2],
    writes: [Vec<u8>; 3],
    flight: usize,
    offset: usize,
    limit: usize,
}

impl Peer {
    fn new(first: Vec<u8>, second: Vec<u8>, limit: usize) -> Self {
        Self {
            replies: [first, second],
            writes: Default::default(),
            flight: 0,
            offset: 0,
            limit,
        }
    }
    fn run(&mut self, client: &impl Client) -> io::Error {
        self.flight = 0;
        self.offset = 0;
        for bytes in &mut self.writes {
            bytes.clear();
        }
        client
            .open("localhost", self)
            .and_then(|mut s| s.flush())
            .unwrap_err()
    }
}

impl Write for Peer {
    fn write(&mut self, data: &[u8]) -> io::Result<usize> {
        self.writes[self.flight].extend(data);
        Ok(data.len())
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

impl Read for Peer {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let Some(reply) = self.replies.get_mut(self.flight) else {
            return Ok(0);
        };
        if reply.is_empty() {
            return Ok(0);
        }
        if self.offset == 0 && reply[0] == 22 && reply.len() >= 76 && reply[43] == 32 {
            let first = &self.writes[0];
            assert_eq!((first[0], first[5], first[43]), (22, 1, 32));
            reply[44..76].copy_from_slice(&first[44..76]);
        }
        let n = buf.len().min(self.limit).min(reply.len() - self.offset);
        buf[..n].copy_from_slice(&reply[self.offset..self.offset + n]);
        self.offset += n;
        if self.offset == reply.len() {
            self.offset = 0;
            self.flight += 1;
        }
        Ok(n)
    }
}

fn observe(
    client: &impl Client,
    first_group: Option<u16>,
    retry: bool,
    fields: &[u8],
    limit: usize,
) -> (io::ErrorKind, String, Vec<u8>) {
    let last = server_hello(&[0; 32], retry, fields);
    let mut peer = match first_group {
        Some(group) => Peer::new(
            server_hello(&[0; 32], true, &field(&group.to_be_bytes())),
            last,
            limit,
        ),
        None => Peer::new(last, vec![], limit),
    };
    let err = peer.run(client);
    assert_eq!(peer.flight, 1 + usize::from(first_group.is_some()));
    (
        err.kind(),
        err.to_string(),
        std::mem::take(&mut peer.writes[peer.flight]),
    )
}

#[cfg_attr(test, test)]
pub(super) fn check() {
    let old = Reference::new(None, false);
    let new = Candidate::new(None, false);
    let mut count = 0;
    let mut compare = |case: &str, first_group, retry, fields: &[u8]| {
        for limit in [16384, 7] {
            let a = observe(&old, first_group, retry, fields, limit);
            let b = observe(&new, first_group, retry, fields, limit);
            assert_eq!(a.0, io::ErrorKind::InvalidData, "{case} {a:?}");
            assert!(
                matches!(a.2.as_slice(), [21, 3, 3, 0, 2, 2, _]),
                "{case} {a:?}"
            );
            assert_eq!(a, b, "{case} first_group={first_group:?} limit={limit}");
            count += 1;
        }
    };
    for (name, fields) in [
        ("retry_absent", vec![]),
        ("retry_empty", field(&[])),
        ("retry_short", field(&[0])),
        ("retry_trailing", field(&[0, 29, 1])),
        ("retry_duplicate", field(&[0, 29]).repeat(2)),
        ("retry_unknown", field(&[0xfe, 0xfe])),
        ("retry_p384", field(&P384.to_be_bytes())),
        ("retry_hybrid", field(&HYBRID.to_be_bytes())),
    ] {
        compare(name, None, true, &fields);
    }
    compare("retry_twice", Some(X25519), true, &field(&[0, 23]));
    for (name, fields) in [
        ("outer_short", vec![0, 51, 0, 2, 0]),
        ("outer_length", vec![0, 51, 0]),
        (
            "outer_duplicate_short",
            [share(P384, &[4]), vec![0, 51, 0, 2, 0]].concat(),
        ),
        ("absent", vec![]),
        ("empty", field(&[])),
        ("short_group", field(&[0])),
        ("no_length", field(&[0, 24])),
        ("short_length", field(&[0, 24, 0])),
        ("empty_key", share(P384, &[])),
        ("short_key", field(&[0, 24, 0, 2, 1])),
        ("trailing", field(&[0, 24, 0, 1, 4, 5])),
        ("duplicate", share(P384, &[4]).repeat(2)),
        ("unoffered", share(0xfefe, &[1])),
        ("not_sent", share(X25519, &[0; 32])),
        ("unoffered_empty", share(0xfefe, &[])),
        ("unoffered_duplicate", share(0xfefe, &[1]).repeat(2)),
    ] {
        compare(name, None, false, &fields);
    }
    for (group, size, retry) in [
        (P384, 97, None),
        (HYBRID, 1120, None),
        (X25519, 32, Some(X25519)),
        (P256, 65, Some(P256)),
    ] {
        for len in [size - 1, size, size + 1] {
            compare(
                &format!("{group} length {len}"),
                retry,
                false,
                &share(group, &vec![0; len]),
            );
        }
        if retry.is_some() {
            compare("stale_share", retry, false, &share(P384, &[4; 97]));
        }
    }
    assert_eq!(count, 78);
    eprintln!("{count} TLS 1.3 key share comparisons passed");
}

// Prebuild the plaintext records so fixture allocation and parsing of the
// client's random session ID stay outside the measured operation.
#[cfg(any(windows, all(target_os = "linux", target_arch = "x86_64")))]
pub(super) fn measure() {
    use std::hint::black_box;
    let old = Reference::new(None, false);
    let new = Candidate::new(None, false);
    for (name, fields, code) in [
        ("tls13_missing_share", vec![], 109),
        ("tls13_short_share", field(&[0, 24, 0, 2, 1]), 50),
        ("tls13_bad_p384", share(P384, &[0; 97]), 47),
        ("tls13_bad_hybrid", share(HYBRID, &[0; 1120]), 47),
    ] {
        let data = server_hello(&[], false, &fields);
        let expected = alerts::handshake_error(&old, &data);
        assert_eq!(expected.0, Some([21, 3, 3, 0, 2, 2, code]));
        assert_eq!(alerts::handshake_error(&new, &data), expected);
        bench::counter::compare(
            name,
            if cfg!(feature = "allocations") { 32 } else { 4 },
            || {
                black_box(alerts::handshake_error(&old, &data));
            },
            || {
                black_box(alerts::handshake_error(&new, &data));
            },
        );
    }
}
