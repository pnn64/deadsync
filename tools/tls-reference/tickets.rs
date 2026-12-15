//! Test-only TLS 1.3 tickets on disposable loopback sessions.
use super::*;
use rustls::ContentType::Handshake;
use std::io;

fn message(body: &[u8]) -> Vec<u8> {
    let n = u16::try_from(body.len()).unwrap().to_be_bytes();
    let mut out = vec![4, 0, n[0], n[1]];
    out.extend_from_slice(body);
    out
}

fn body(identity: &[u8], extensions: &[u8]) -> Vec<u8> {
    let mut out = vec![0, 0, 0, 60, 0, 0, 0, 7, 2, 1, 2];
    for field in [identity, extensions] {
        out.extend_from_slice(&u16::try_from(field.len()).unwrap().to_be_bytes());
        out.extend_from_slice(field);
    }
    out
}

#[derive(Default)]
struct Hello(Vec<u8>);
impl Write for Hello {
    fn write(&mut self, data: &[u8]) -> io::Result<usize> {
        self.0.extend_from_slice(data);
        Ok(data.len())
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}
impl Read for Hello {
    fn read(&mut self, _: &mut [u8]) -> io::Result<usize> {
        Ok(0)
    }
}

fn offered(client: &impl Client) -> Option<Vec<u8>> {
    identity_and_age(client).map(|(id, _)| id)
}

fn identity_and_age(client: &impl Client) -> Option<(Vec<u8>, u32)> {
    let mut hello = Hello::default();
    let _ = client
        .open("localhost", &mut hello)
        .and_then(|mut s| s.flush());
    let mut data = extension(&hello.0, 41)?;
    let mut ids = vector(&mut data, 2);
    let id = vector(&mut ids, 2).to_vec();
    let age = u32::from_be_bytes(ids.try_into().unwrap());
    Some((id, age))
}

// Read the next ClientHello from each implementation after issuing a
// single ticket. Advance only the clients, leaving the peer clock alone.
fn expiry(ca: &'static [u8], server: &Arc<ServerConfig>) {
    use configuration::clock::Clock;
    let start = rustls::pki_types::UnixTime::now().as_secs();
    let mut count = 0;
    for (lifetime, elapsed, expected) in [
        (0u32, Some(604801u64), Some(604801007u32)),
        (0, Some(4294968), Some(6)),
        (60, Some(60), Some(60007)),
        (60, Some(61), None),
        (u32::MAX, Some(604800), Some(604800007)),
        (u32::MAX, Some(604801), None),
        (60, None, None),
    ] {
        let mut fields = body(b"clock", &[]);
        fields[..4].copy_from_slice(&lifetime.to_be_bytes());
        let ticket = message(&fields);
        fn run(
            client: &impl Client,
            server: &Arc<ServerConfig>,
            ticket: &[u8],
        ) -> Option<(Vec<u8>, u32)> {
            assert_eq!(
                alerts::receive(client, server, Handshake, &[ticket]),
                (None, Ok(1))
            );
            let offer = identity_and_age(client);
            assert_eq!(offered(client), None);
            offer
        }
        let later = elapsed.map(|age| start + age);
        let a = Clock::new(start, later, 0);
        let b = Clock::new(start, later, 0);
        let old = run(&a.reference(ca, true), server, &ticket);
        assert_eq!(old, expected.map(|age| (b"clock".to_vec(), age)));
        assert_eq!(
            run(&b.native(ca, true), server, &ticket),
            old,
            "lifetime={lifetime} elapsed={elapsed:?}"
        );
        assert_eq!((a.count(), b.count()), (3, 3));
        count += 1;
    }
    for resume in [true, false] {
        let ticket = message(&body(b"clock", &[]));
        let a = Clock::new(start, None, 2);
        let b = Clock::new(start, None, 2);
        let expected = alerts::receive(&a.reference(ca, resume), server, Handshake, &[&ticket]);
        assert!(expected.1.is_err());
        assert_eq!(
            alerts::receive(&b.native(ca, resume), server, Handshake, &[&ticket]),
            expected
        );
        assert_eq!((a.count(), b.count()), (2, 2));
        count += 1;
    }
    eprintln!("{count} TLS 1.3 clock comparisons passed");
}

pub(super) fn vector<'a>(src: &mut &'a [u8], width: usize) -> &'a [u8] {
    let n = src[..width]
        .iter()
        .fold(0usize, |n, &b| (n << 8) | b as usize);
    let (data, tail) = src[width..].split_at(n);
    *src = tail;
    data
}

pub(super) fn extension(bytes: &[u8], kind: u16) -> Option<&[u8]> {
    assert_eq!(bytes[0], 22);
    assert_eq!(bytes[5], 1);
    let mut fields = &bytes[5 + 4 + 2 + 32..];
    vector(&mut fields, 1);
    vector(&mut fields, 2);
    vector(&mut fields, 1);
    let mut exts = vector(&mut fields, 2);
    while !exts.is_empty() {
        let ty = u16::from_be_bytes(exts[..2].try_into().unwrap());
        exts = &exts[2..];
        let data = vector(&mut exts, 2);
        if ty == kind {
            return Some(data);
        }
    }
    None
}

pub(super) fn check(ca: &'static [u8], peer: &Arc<ServerConfig>) {
    let mut cfg = (**peer).clone();
    cfg.send_tls13_tickets = 0;
    let server = Arc::new(cfg);
    expiry(ca, &server);
    let old = Reference::new(Some(ca), false);
    let new = Candidate::new(Some(ca), false);
    let mut count = 0;
    let mut compare = |data: &[u8]| {
        let expected = alerts::receive(&old, &server, Handshake, &[&message(data)]);
        assert_eq!(
            alerts::receive(&new, &server, Handshake, &[&message(data)]),
            expected,
            "{data:?}"
        );
        count += 1;
    };
    let valid = body(&[5, 6], &[]);
    for n in 0..=valid.len() {
        compare(&valid[..n]);
    }
    compare(&body(&[], &[]));
    let mut extra = valid.clone();
    extra.push(0);
    compare(&extra);
    let early = [0, 42, 0, 4, 0, 0, 0, 12];
    for n in 1..=early.len() {
        compare(&body(&[5], &early[..n]));
    }
    for ext in [
        &early.repeat(2)[..],
        &[0, 42, 0, 2, 0, 1],
        &[0, 42, 0, 5, 0, 0, 0, 0, 0],
        &[0, 8, 0, 0],
        &[0, 8, 0, 0, 0, 8, 0, 0],
        &[255, 255, 0, 0, 255, 255, 0, 0],
    ] {
        compare(&body(&[5], ext));
    }
    for id in [1, 32, 33, 255, 256, 512] {
        compare(&body(&vec![1; id], &[0, 8, 0, 0, 0, 42, 0, 4, 0, 0, 0, 1]));
    }
    let full = message(&valid);
    for n in 1..full.len() {
        let chunks = [&full[..n], &full[n..]];
        assert_eq!(
            alerts::receive(&new, &server, Handshake, &chunks),
            alerts::receive(&old, &server, Handshake, &chunks)
        );
        count += 1;
    }
    assert_eq!(offered(&old), None);
    assert_eq!(offered(&new), None);
    eprintln!("{count} TLS 1.3 ticket comparisons passed");
    let old = Reference::new(Some(ca), true);
    let new = Candidate::new(Some(ca), true);
    // Reserving the ticket at open time keeps a second connection from
    // using it, even when the first one never sends its ClientHello.
    fn reserve(client: &impl Client, server: &Arc<ServerConfig>, ticket: &[u8]) {
        assert_eq!(
            alerts::receive(client, server, Handshake, &[ticket]),
            (None, Ok(1))
        );
        let mut hello = Hello::default();
        let pending = client.open("localhost", &mut hello).unwrap();
        assert_eq!(offered(client), None);
        drop(pending);
        assert!(hello.0.is_empty());
        assert_eq!(offered(client), None);
    }
    reserve(&old, &server, &full);
    reserve(&new, &server, &full);
    let mut zero = body(b"no-life", &[]);
    zero[..4].fill(0);
    for lifetime in [0u32, 60, 604800, u32::MAX] {
        zero[..4].copy_from_slice(&lifetime.to_be_bytes());
        let ticket = message(&zero);
        assert_eq!(
            alerts::receive(&old, &server, Handshake, &[&ticket]),
            (None, Ok(1))
        );
        assert_eq!(
            alerts::receive(&new, &server, Handshake, &[&ticket]),
            (None, Ok(1))
        );
        let expected = offered(&old);
        assert_eq!(expected.as_deref(), Some(&b"no-life"[..]));
        assert_eq!(offered(&new), expected);
        assert_eq!(offered(&old), None);
        assert_eq!(offered(&new), None);
    }
    // One encrypted record carrying more tickets than the cache can hold.
    for size in [1, 32, 33, 256] {
        let mut batch = Vec::new();
        for index in 0..12 {
            let mut fields = body(&vec![index; size], &[]);
            fields[10] = index;
            batch.extend(message(&fields));
        }
        assert_eq!(
            alerts::receive(&old, &server, Handshake, &[&batch]),
            (None, Ok(1))
        );
        assert_eq!(
            alerts::receive(&new, &server, Handshake, &[&batch]),
            (None, Ok(1))
        );
        for index in (4..12).rev() {
            let expected = offered(&old);
            assert_eq!(expected, Some(vec![index; size]));
            assert_eq!(offered(&new), expected);
        }
        assert_eq!(offered(&old), None);
        assert_eq!(offered(&new), None);
    }
    eprintln!("TLS 1.3 ticket order and single-use checks passed");
}
