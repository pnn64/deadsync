//! Observe the first key shares and the negotiated handshake kind on
//! consecutive connections to a single host with changing TLS policy.
use super::*;
use rustls::{
    HandshakeKind,
    crypto::{
        SupportedKxGroup,
        aws_lc_rs::{default_provider, kx_group},
    },
};
use std::io;
use tickets::{extension, vector};

pub(super) fn peer(group: &'static dyn SupportedKxGroup, count: usize) -> Arc<ServerConfig> {
    let mut provider = default_provider();
    provider.kx_groups = vec![group];
    let mut server = server_with_provider(&version::TLS13, provider);
    Arc::get_mut(&mut server).unwrap().send_tls13_tickets = count;
    server
}

#[derive(Debug, PartialEq)]
struct Observation {
    groups: Vec<u16>,
    psk: bool,
    kind: HandshakeKind,
}

struct Capture<'a>(TcpStream, &'a mut Vec<u8>);
impl Write for Capture<'_> {
    fn write(&mut self, data: &[u8]) -> io::Result<usize> {
        let n = self.0.write(data)?;
        self.1.extend_from_slice(&data[..n]);
        Ok(n)
    }
    fn flush(&mut self) -> io::Result<()> {
        self.0.flush()
    }
}
impl Read for Capture<'_> {
    fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
        self.0.read(out)
    }
}

fn connect(client: &impl Client, cfg: &Arc<ServerConfig>) -> Observation {
    named(client, cfg, "localhost")
}

fn named(client: &impl Client, cfg: &Arc<ServerConfig>, host: &str) -> Observation {
    let (kind, hello) = checks::exchange(
        |tcp| {
            let mut s = tls(tcp, cfg);
            let mut byte = [0];
            s.read_exact(&mut byte).unwrap();
            checks::reply(&mut s, &byte);
            s.conn.handshake_kind().unwrap()
        },
        |addr| {
            let mut bytes = Vec::new();
            let mut s = client.open(host, Capture(dial(addr), &mut bytes)).unwrap();
            checks::reply(&mut s, b"p");
            let mut echo = [0];
            s.read_exact(&mut echo).unwrap();
            assert_eq!(echo, *b"p");
            drop(s);
            bytes
        },
    );
    let mut data = extension(&hello, 51).unwrap();
    let mut entries = vector(&mut data, 2);
    let mut groups = Vec::new();
    while !entries.is_empty() {
        groups.push(u16::from_be_bytes(entries[..2].try_into().unwrap()));
        entries = &entries[2..];
        assert!(!vector(&mut entries, 2).is_empty());
    }
    Observation {
        groups,
        psk: extension(&hello, 41).is_some(),
        kind,
    }
}

// A single server flight suffices for P-384. Interrupt either side of
// authentication without depending on TCP packet boundaries or timing.
struct Interrupted {
    server: rustls::ServerConnection,
    flight: io::Cursor<Vec<u8>>,
    corrupt: bool,
}
impl Write for Interrupted {
    fn write(&mut self, mut data: &[u8]) -> io::Result<usize> {
        if self.flight.get_ref().is_empty() {
            let n = self.server.read_tls(&mut data)?;
            self.server.process_new_packets().unwrap();
            return Ok(n);
        }
        // Ignore the compatibility ChangeCipherSpec. Refuse the encrypted
        // client Finished, or sink the alert after a corrupted server flight.
        if !self.corrupt && !data.is_empty() && data != [20, 3, 3, 0, 1, 1] {
            return Err(io::ErrorKind::BrokenPipe.into());
        }
        Ok(data.len())
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}
impl Read for Interrupted {
    fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
        if self.flight.get_ref().is_empty() {
            let bytes = self.flight.get_mut();
            while self.server.wants_write() {
                self.server.write_tls(bytes)?;
            }
            if self.corrupt {
                *bytes.last_mut().unwrap() ^= 1;
            }
        }
        self.flight.read(out)
    }
}

fn interrupted<C: Client>(
    ca: &'static [u8],
    cfg: &Arc<ServerConfig>,
    corrupt: bool,
) -> Observation {
    let client = C::new(Some(ca), true);
    let io = Interrupted {
        server: rustls::ServerConnection::new(cfg.clone()).unwrap(),
        flight: io::Cursor::default(),
        corrupt,
    };
    let err = client
        .open("localhost", io)
        .and_then(|mut s| s.flush())
        .unwrap_err();
    assert_eq!(
        err.kind(),
        if corrupt {
            io::ErrorKind::InvalidData
        } else {
            io::ErrorKind::BrokenPipe
        }
    );
    connect(&client, cfg)
}

pub(super) fn check(ca: &'static [u8]) {
    let x = peer(kx_group::X25519, 0);
    let p = peer(kx_group::SECP256R1, 0);
    let h = peer(kx_group::X25519MLKEM768, 0);
    let q = peer(kx_group::SECP384R1, 0);
    let old_version = server(&version::TLS12);
    let issue = peer(kx_group::X25519, 2);
    let mut switched = peer(kx_group::SECP256R1, 0);
    Arc::get_mut(&mut switched).unwrap().session_storage = issue.session_storage.clone();
    let mut count = 0;
    for (resume, sequence) in [
        (true, &[&x, &x, &p, &p, &h, &h, &q, &q][..]),
        (
            true,
            &[
                &old_version,
                &old_version,
                &x,
                &old_version,
                &old_version,
                &x,
            ][..],
        ),
        (true, &[&issue, &switched, &switched, &switched][..]),
        (
            true,
            &[&issue, &old_version, &old_version, &old_version, &x][..],
        ),
        (false, &[&x, &x, &issue, &x][..]),
    ] {
        let old = Reference::new(Some(ca), resume);
        let new = Candidate::new(Some(ca), resume);
        for cfg in sequence {
            let expected = connect(&old, cfg);
            let actual = connect(&new, cfg);
            assert_eq!(actual, expected, "connection {count}");
            count += 1;
        }
    }
    for corrupt in [true, false] {
        let expected = interrupted::<Reference>(ca, &q, corrupt);
        let actual = interrupted::<Candidate>(ca, &q, corrupt);
        assert_eq!(actual, expected, "corrupt server flight = {corrupt}");
        count += 1;
    }
    eprintln!("{count} hints passed");
}

// All names resolve to a loopback socket. Only the authenticated TLS
// identity changes, so cache ownership is independent of the address.
pub(super) fn hosts(ca: &'static [u8]) {
    const FIRST: &str = "first.cache.test";
    let tls13 = peer(kx_group::X25519, 1);
    let tls12 = server(&version::TLS12);
    let fill = peer(kx_group::X25519MLKEM768, 0);
    let names: Vec<_> = (0..32).map(|i| format!("h{i}.cache.test")).collect();
    let mut count = 0;
    for cfg in [&tls12, &tls13] {
        let old = Reference::new(Some(ca), true);
        let new = Candidate::new(Some(ca), true);
        let mut compare = |server: &Arc<ServerConfig>, host: &str| {
            let expected = named(&old, server, host);
            let actual = named(&new, server, host);
            assert_eq!(actual, expected, "host observation {count}");
            count += 1;
            expected.kind
        };
        compare(cfg, FIRST);
        for name in &names {
            // Close after the first ClientHello, before authentication.
            fn stop(client: &impl Client, name: &str) {
                let io = std::io::Cursor::new(Vec::new());
                assert!(client.open(name, io).and_then(|mut s| s.flush()).is_err());
            }
            stop(&old, name);
            stop(&new, name);
        }
        assert_eq!(compare(cfg, FIRST), HandshakeKind::Resumed);
        for name in &names[..31] {
            compare(&fill, name);
        }
        // Looking up and updating the oldest entry must not refresh its position.
        assert_eq!(compare(cfg, FIRST), HandshakeKind::Resumed);
        compare(&fill, &names[31]);
        assert_ne!(compare(cfg, FIRST), HandshakeKind::Resumed);
    }
    // Leave the ticket unread on one authenticated stream while other
    // connections displace its host. The arriving ticket must reinsert
    // only its own state, without restoring the old key exchange hint.
    fn delayed<C: Client>(
        ca: &'static [u8],
        cfg: &Arc<ServerConfig>,
        fill: &Arc<ServerConfig>,
        names: &[String],
    ) -> Observation {
        let client = C::new(Some(ca), true);
        checks::exchange(
            |tcp| {
                let mut s = tls(tcp, cfg);
                let mut echo = [0];
                s.read_exact(&mut echo).unwrap();
                checks::reply(&mut s, &echo);
            },
            |addr| {
                let mut s = client.open(FIRST, dial(addr)).unwrap();
                checks::reply(&mut s, b"p");
                for name in names {
                    named(&client, fill, name);
                }
                let mut echo = [0];
                s.read_exact(&mut echo).unwrap();
                assert_eq!(echo, *b"p");
            },
        );
        named(&client, cfg, FIRST)
    }
    let old = delayed::<Reference>(ca, &tls13, &fill, &names);
    let new = delayed::<Candidate>(ca, &tls13, &fill, &names);
    assert!(old.psk);
    assert_eq!(new, old, "ticket received after host eviction");
    eprintln!("{} hosts passed", count + 1);
}
