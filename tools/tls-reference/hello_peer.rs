//! Exercise the same client as the loopback benchmark, with deliberately
//! fragmented records, partial I/O and a Rustls server in memory.
use super::{
    Arc, ServerConnection, default_provider, hello, kx_group,
    local::{client::Client, x509::Anchor},
    server,
};
use rustls::{HandshakeKind, ServerConfig, crypto::aws_lc_rs::cipher_suite::*};
use std::io::{self, Read, Write};

#[derive(Default)]
enum Fault {
    #[default]
    None,
    Session,
    Version,
    Tag,
    Application,
    Truncate,
    Signature12,
    Finished12,
    Ccs12,
}

struct Peer {
    conn: ServerConnection,
    output: Vec<u8>,
    pos: usize,
    limit: usize,
    fault: Fault,
    echoed: usize,
}

impl Peer {
    fn new(config: &Arc<ServerConfig>, limit: usize, fault: Fault) -> Self {
        Self {
            conn: ServerConnection::new(config.clone()).unwrap(),
            output: Vec::new(),
            pos: 0,
            limit,
            fault,
            echoed: 0,
        }
    }
}
impl Write for Peer {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        let n = self.conn.read_tls(&mut &buf[..buf.len().min(self.limit)])?;
        let state = self.conn.process_new_packets().map_err(io::Error::other)?;
        let len = state.plaintext_bytes_to_read();
        if len > 0 {
            let mut plain = vec![0; len];
            self.conn.reader().read_exact(&mut plain)?;
            if self.echoed == 0
                && self.conn.protocol_version() == Some(rustls::ProtocolVersion::TLSv1_3)
            {
                self.conn.refresh_traffic_keys().unwrap();
            }
            self.echoed += len;
            self.conn.writer().write_all(&plain)?;
            if plain == b"end" {
                self.conn.send_close_notify();
            }
        }
        Ok(n)
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}
impl Read for Peer {
    fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
        if self.pos == self.output.len() {
            self.output.clear();
            self.pos = 0;
            while self.conn.wants_write() {
                assert_ne!(self.conn.write_tls(&mut self.output)?, 0);
            }
            if self.output.is_empty() {
                return Ok(0);
            }
            match self.fault {
                Fault::None => (),
                Fault::Signature12 => {
                    let mut data = self.output.as_mut_slice();
                    'records: loop {
                        let size = usize::from(u16::from_be_bytes([data[3], data[4]]));
                        let (record, tail) = data.split_at_mut(size + 5);
                        let mut messages = &mut record[5..];
                        while !messages.is_empty() {
                            let len = usize::from(u16::from_be_bytes([messages[2], messages[3]]));
                            let (msg, rest) = messages.split_at_mut(4 + len);
                            if msg[0] == 12 {
                                *msg.last_mut().unwrap() ^= 1;
                                break 'records;
                            }
                            messages = rest;
                        }
                        data = tail;
                    }
                }
                Fault::Ccs12 | Fault::Finished12 => {
                    let mut records = self.output.as_mut_slice();
                    while !records.is_empty() {
                        let size = usize::from(u16::from_be_bytes([records[3], records[4]]));
                        let (record, rest) = records.split_at_mut(5 + size);
                        records = rest;
                        if record != [20, 3, 3, 0, 1, 1] {
                            continue;
                        }
                        if matches!(self.fault, Fault::Ccs12) {
                            record[5] = 0;
                        } else {
                            *records.last_mut().unwrap() ^= 1;
                        }
                        break;
                    }
                }
                Fault::Session => self.output[5 + 39] ^= 1,
                Fault::Version => self.output[5 + 5] = 4,
                Fault::Tag => *self.output.last_mut().unwrap() ^= 1,
                Fault::Truncate => {
                    self.output.pop();
                }
                Fault::Application if self.echoed > 0 => *self.output.last_mut().unwrap() ^= 1,
                Fault::Application => (),
            }
        }
        let n = (self.output.len() - self.pos)
            .min(self.limit)
            .min(out.len());
        out[..n].copy_from_slice(&self.output[self.pos..self.pos + n]);
        self.pos += n;
        Ok(n)
    }
}

fn roundtrip(
    client: &Client<'_>,
    config: &Arc<ServerConfig>,
    group: u16,
    retry: bool,
    resumed: bool,
    limit: usize,
) {
    let mut peer = Peer::new(config, limit, Fault::None);
    {
        let mut stream = client.connect(&mut peer).unwrap();
        assert_eq!(
            (stream.group(), stream.retried(), stream.resumed()),
            (group, retry, resumed)
        );
        assert_eq!(stream.alpn(), Some(&b"http/1.1"[..]));
        for msg in [&b"proof"[..], &[7; 17001], b"end"] {
            stream.write_all(msg).unwrap();
            let mut buf = vec![0; msg.len()];
            stream.read_exact(&mut buf).unwrap();
            assert_eq!(buf, msg);
        }
        assert_eq!(stream.read(&mut [0]).unwrap(), 0);
    }
    assert_eq!(
        peer.conn.handshake_kind(),
        Some(if resumed {
            HandshakeKind::Resumed
        } else if retry {
            HandshakeKind::FullWithHelloRetryRequest
        } else {
            HandshakeKind::Full
        })
    );
}

fn tls12(roots: &[Anchor<'_>]) {
    for (group, kx, tickets, optional, limit) in [
        (hello::X25519, kx_group::X25519, false, false, 1),
        (hello::P256, kx_group::SECP256R1, true, false, 43),
        (hello::P384, kx_group::SECP384R1, true, true, 16384),
    ] {
        let mut provider = default_provider();
        provider.kx_groups = vec![kx];
        let mut config = super::test_server::configure(
            provider.clone(),
            true,
            std::path::Path::new("."),
            optional,
        );
        if tickets {
            config.ticketer = rustls::crypto::aws_lc_rs::Ticketer::new().unwrap();
            config.session_storage = Arc::new(rustls::server::NoServerSessionStorage {});
        }
        config.max_fragment_size = Some(512);
        let config = Arc::new(config);
        let client = Client::new("localhost", roots, &[b"http/1.1"], true);
        roundtrip(&client, &config, group, false, false, limit);
        roundtrip(&client, &config, group, false, true, limit);
        roundtrip(&client, &config, group, false, true, limit);
        // A bad authentication tag on a resumed Finished must invalidate
        // the cached session, including reusable stateless tickets.
        let mut bad = Peer::new(&config, limit, Fault::Finished12);
        let err = client.connect(&mut bad).err().unwrap();
        assert_eq!(err.kind(), io::ErrorKind::InvalidData);
        assert_eq!(bad.conn.handshake_kind(), Some(HandshakeKind::Resumed));
        roundtrip(&client, &config, group, false, false, limit);
        // Losing the peer cache or ticket key requires a new authenticated exchange.
        let other = Arc::new(server(provider, true));
        roundtrip(&client, &other, group, false, false, limit);
    }
    let peer = Arc::new(server(default_provider(), true));
    let client = Client::new("localhost", roots, &[], false);
    for fault in [
        Fault::Signature12,
        Fault::Finished12,
        Fault::Ccs12,
        Fault::Truncate,
    ] {
        let error = client.connect(Peer::new(&peer, 4096, fault)).err().unwrap();
        assert!(matches!(
            error.kind(),
            io::ErrorKind::InvalidData | io::ErrorKind::UnexpectedEof
        ));
    }
    let untrusted = Client::new("unrelated.test", roots, &[], false);
    assert!(
        untrusted
            .connect(Peer::new(&peer, 4096, Fault::None))
            .is_err()
    );
    let mut stream = client
        .connect(Peer::new(&peer, 4096, Fault::Application))
        .unwrap();
    assert!(stream.is_tls12());
    stream.write_all(b"proof").unwrap();
    let mut output = [0; 5];
    assert!(stream.read(&mut output).is_err());
    assert_eq!(output, [0; 5]);
    assert!(stream.write_all(b"proof").is_err());
    eprintln!(
        "TLS 1.2 full, session ID, ticket, optional authentication, OCSP, decline and rejection checks passed"
    );
}
pub(super) fn run() {
    let ca = std::fs::read("ca.der").unwrap();
    let roots = [Anchor::from_der(&ca).unwrap()];
    if !std::path::Path::new("mldsa.id").exists() {
        tls12(&roots);
    }
    for (suite, group, kx, limit) in [
        (
            TLS13_AES_128_GCM_SHA256,
            hello::HYBRID,
            kx_group::X25519MLKEM768,
            1,
        ),
        (
            TLS13_AES_256_GCM_SHA384,
            hello::P384,
            kx_group::SECP384R1,
            37,
        ),
        (
            TLS13_CHACHA20_POLY1305_SHA256,
            hello::X25519,
            kx_group::X25519,
            13,
        ),
        (
            TLS13_AES_256_GCM_SHA384,
            hello::P256,
            kx_group::SECP256R1,
            8192,
        ),
    ] {
        let mut provider = default_provider();
        provider.cipher_suites = vec![suite];
        provider.kx_groups = vec![kx];
        let mut config = server(provider, false);
        config.max_fragment_size = Some(512);
        let config = Arc::new(config);
        let client = Client::new("localhost", &roots, &[b"http/1.1"], true);
        roundtrip(
            &client,
            &config,
            group,
            matches!(group, hello::P256 | hello::X25519),
            false,
            limit,
        );
        roundtrip(&client, &config, group, false, true, limit);
        if group == hello::HYBRID {
            // The same server keeps its ticket store but changes its group.
            // Recompute the PSK binder over the retry transcript.
            let mut provider = default_provider();
            provider.cipher_suites = vec![suite];
            provider.kx_groups = vec![kx_group::X25519];
            let mut other = server(provider.clone(), false);
            other.session_storage = config.session_storage.clone();
            roundtrip(&client, &Arc::new(other), hello::X25519, true, true, 127);
            // An empty server cache forces full authentication even though
            // the client offered a ticket and remembered the new group.
            roundtrip(
                &client,
                &Arc::new(server(provider, false)),
                hello::X25519,
                false,
                false,
                127,
            );
        }
    }
    let peer = Arc::new(server(default_provider(), false));
    let trusted = Client::new("localhost", &roots, &[], false);
    for fault in [Fault::Version, Fault::Session, Fault::Tag, Fault::Truncate] {
        let error = trusted
            .connect(Peer::new(&peer, 4096, fault))
            .err()
            .unwrap();
        assert!(matches!(
            error.kind(),
            io::ErrorKind::InvalidData | io::ErrorKind::UnexpectedEof
        ));
    }
    for (client, expected) in [
        (
            Client::new("unrelated.test", &roots, &[], false),
            "invalid peer certificate: certificate not valid for name \"unrelated.test\"",
        ),
        (
            Client::new("localhost", &[], &[], false),
            "invalid peer certificate: UnknownIssuer",
        ),
    ] {
        let err = client
            .connect(Peer::new(&peer, 4096, Fault::None))
            .err()
            .unwrap();
        assert_eq!(err.kind(), io::ErrorKind::InvalidData);
        assert!(err.to_string().starts_with(expected), "{err}");
    }
    let mut stream = trusted
        .connect(Peer::new(&peer, 4096, Fault::Application))
        .unwrap();
    assert!(stream.alpn().is_none());
    stream.write_all(b"proof").unwrap();
    let mut out = [0; 5];
    assert!(stream.read(&mut out).is_err());
    assert_eq!(out, [0; 5]);
    assert!(stream.write_all(b"proof").is_err());
    eprintln!("TLS 1.3 streamed full, retry, resumed, KeyUpdate, close and rejection cases passed");
}
