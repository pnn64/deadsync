//! Test-only instrumentation. Hold the ephemeral X25519 result in memory
//! just long enough to replay the same handshake. No secrets go to disk.
use crate::{
    record::{Aes, ChaCha, Cipher, Receiver, Version},
    schedule::{ScheduleHash, Secret, Transcript},
};
use deadlib_hash::{Sha256, Sha384};
use rustls::{
    ClientConfig, ClientConnection, Error, HandshakeKind, NamedGroup, RootCertStore, ServerConfig,
    ServerConnection, SupportedCipherSuite,
    crypto::{
        ActiveKeyExchange, SharedSecret, SupportedKxGroup,
        aws_lc_rs::{
            cipher_suite::*,
            default_provider,
            kx_group::{SECP256R1, X25519},
        },
    },
    version,
};
use std::{cell::Cell, io::Write, sync::Arc};

thread_local! {
    static SHARED: Cell<Option<SharedSecret>> = const { Cell::new(None) };
}

#[derive(Debug)]
struct Capture;
struct Active(Box<dyn ActiveKeyExchange>);
impl SupportedKxGroup for Capture {
    fn start(&self) -> Result<Box<dyn ActiveKeyExchange>, Error> {
        Ok(Box::new(Active(X25519.start()?)))
    }
    fn name(&self) -> NamedGroup {
        X25519.name()
    }
}
impl ActiveKeyExchange for Active {
    fn pub_key(&self) -> &[u8] {
        self.0.pub_key()
    }
    fn group(&self) -> NamedGroup {
        self.0.group()
    }
    fn complete(self: Box<Self>, key: &[u8]) -> Result<SharedSecret, Error> {
        let shared = self.0.complete(key)?;
        assert!(
            SHARED
                .replace(Some(SharedSecret::from(shared.secret_bytes())))
                .is_none()
        );
        Ok(shared)
    }
}

#[derive(Debug, Default)]
struct Exporter(std::sync::Mutex<Vec<u8>>);
impl rustls::KeyLog for Exporter {
    fn log(&self, label: &str, _: &[u8], secret: &[u8]) {
        if label == "EXPORTER_SECRET" {
            *self.0.lock().unwrap() = secret.to_vec();
        }
    }
}

fn transfer(from: &mut rustls::Connection, to: &mut rustls::Connection) -> Vec<Vec<u8>> {
    let mut wire = Vec::new();
    while from.wants_write() {
        assert_ne!(from.write_tls(&mut wire).unwrap(), 0);
    }
    let mut src = wire.as_slice();
    while !src.is_empty() {
        assert_ne!(to.read_tls(&mut src).unwrap(), 0);
        to.process_new_packets().unwrap();
    }
    let mut records = Vec::new();
    while !wire.is_empty() {
        let n = 5 + u16::from_be_bytes([wire[3], wire[4]]) as usize;
        let rest = wire.split_off(n);
        if wire[0] != 20 {
            records.push(wire);
        }
        wire = rest;
    }
    records
}

fn hello(records: &[Vec<u8>], kind: u8) -> &[u8] {
    assert_eq!(records[0][0], 22);
    assert_eq!(records[0][5], kind);
    &records[0][5..]
}

fn decoder<C: Cipher, H: ScheduleHash, const N: usize>(secret: &Secret<H>) -> Receiver<C> {
    let k = secret.record_keys::<N>();
    Receiver::new(Version::Tls13, &k.key, k.iv, 0).unwrap()
}

fn open<C: Cipher>(r: &mut Receiver<C>, records: &mut [Vec<u8>], kind: u8) -> Vec<u8> {
    let mut out = Vec::new();
    for record in records {
        let (actual, msg) = r.open(record).unwrap();
        assert_eq!(actual, kind);
        out.extend_from_slice(msg);
    }
    out
}

fn run_suite<H: ScheduleHash, C: Cipher, const N: usize>(suite: SupportedCipherSuite, retry: bool) {
    let mut provider = default_provider();
    provider.cipher_suites = vec![suite];
    provider.kx_groups = vec![X25519];
    let mut server = ServerConfig::builder_with_provider(Arc::new(provider.clone()))
        .with_protocol_versions(&[&version::TLS13])
        .unwrap()
        .with_no_client_auth()
        .with_single_cert(
            vec![std::fs::read("leaf.der").unwrap().into()],
            rustls::pki_types::PrivatePkcs8KeyDer::from(std::fs::read("key.der").unwrap()).into(),
        )
        .unwrap();
    server.send_tls13_tickets = 1;
    let server = Arc::new(server);
    let mut roots = RootCertStore::empty();
    roots.add(std::fs::read("ca.der").unwrap().into()).unwrap();
    provider.kx_groups = vec![&Capture];
    if retry {
        provider.kx_groups.insert(0, SECP256R1);
    }
    let exporter = Arc::new(Exporter::default());
    let mut client = ClientConfig::builder_with_provider(Arc::new(provider))
        .with_protocol_versions(&[&version::TLS13])
        .unwrap()
        .with_root_certificates(roots)
        .with_no_client_auth();
    client.key_log = exporter.clone();
    let client = Arc::new(client);
    let mut psk: Option<Secret<H>> = None;
    for resumed in [false, true] {
        let mut c = rustls::Connection::Client(
            ClientConnection::new(client.clone(), "localhost".try_into().unwrap()).unwrap(),
        );
        let mut s = rustls::Connection::Server(ServerConnection::new(server.clone()).unwrap());
        let mut ch = transfer(&mut c, &mut s);
        let mut sh = transfer(&mut s, &mut c);
        let mut t = Transcript::<H>::default();
        let kind = if retry && !resumed {
            t = Transcript::after_retry(hello(&ch, 1), hello(&sh, 2));
            ch = transfer(&mut c, &mut s);
            sh = transfer(&mut s, &mut c);
            HandshakeKind::FullWithHelloRetryRequest
        } else if resumed {
            HandshakeKind::Resumed
        } else {
            HandshakeKind::Full
        };
        let ch = hello(&ch, 1);
        if let Some(psk) = &psk {
            // The test client offers a single PSK as its last extension.
            let (prefix, binders) = ch.split_at(ch.len() - H::LEN - 3);
            assert_eq!(binders[..3], [0, (H::LEN + 1) as u8, H::LEN as u8]);
            let mut truncated = Transcript::<H>::default();
            truncated.push(prefix);
            assert_eq!(psk.binder(&truncated).as_ref(), &binders[3..]);
        }
        t.push(ch);
        t.push(hello(&sh, 2));
        let shared = SHARED.take().unwrap();
        let mut h = t.handshake(shared.secret_bytes(), psk.as_ref());
        let decoder = decoder::<C, H, N>;
        let flight = open(&mut decoder(&h.server), &mut sh[1..], 22);
        let (messages, finished) = flight.split_at(flight.len() - 4 - H::LEN);
        assert_eq!(finished[..4], [20, 0, 0, H::LEN as u8]);
        for fragment in messages.chunks(37) {
            h.transcript.push(fragment);
        }
        let mut tx = decoder(&h.client);
        let app = h.verify(&finished[4..], &[]).unwrap();
        let client_fin = open(&mut tx, &mut transfer(&mut c, &mut s), 22);
        assert_eq!(client_fin[..4], finished[..4]);
        assert_eq!(&client_fin[4..], app.client_finished.as_ref());
        assert_eq!(app.exporter.bytes(), *exporter.0.lock().unwrap());
        assert_eq!(c.handshake_kind(), Some(kind));
        assert!(!c.is_handshaking() && !s.is_handshaking());
        let mut rx = decoder(&app.server);
        let ticket = open(&mut rx, &mut transfer(&mut s, &mut c), 22);
        assert_eq!(ticket[0], 4);
        let nonce = &ticket[13..13 + ticket[12] as usize];
        let mut tx = decoder(&app.client);
        c.writer().write_all(b"first").unwrap();
        assert_eq!(open(&mut tx, &mut transfer(&mut c, &mut s), 23), b"first");
        s.writer().write_all(b"reply").unwrap();
        assert_eq!(open(&mut rx, &mut transfer(&mut s, &mut c), 23), b"reply");
        #[cfg(any(windows, target_os = "linux"))]
        if !retry && suite.suite() != TLS13_CHACHA20_POLY1305_SHA256.suite() {
            crate::schedule_bench::Trace {
                suite: suite.tls13().unwrap(),
                client_hello: ch,
                server_hello: hello(&sh, 2),
                shared: shared.secret_bytes(),
                psk: psk.as_ref(),
                messages,
                finished,
                nonce,
            }
            .check::<N>();
        }
        psk = app.ticket(nonce);
        c.refresh_traffic_keys().unwrap();
        assert_eq!(
            open(&mut tx, &mut transfer(&mut c, &mut s), 22),
            [24, 0, 0, 1, 1]
        );
        c.writer().write_all(b"updated").unwrap();
        assert_eq!(
            open(
                &mut decoder(&app.client.update()),
                &mut transfer(&mut c, &mut s),
                23
            ),
            b"updated"
        );
        s.writer().write_all(b"updated reply").unwrap();
        let mut reply = transfer(&mut s, &mut c);
        assert_eq!(open(&mut rx, &mut reply[..1], 22), [24, 0, 0, 1, 0]);
        assert_eq!(
            open(&mut decoder(&app.server.update()), &mut reply[1..], 23),
            b"updated reply"
        );
        eprintln!(
            "{:?} {kind:?} Finished, exporter, ticket, records and updates passed",
            suite.suite()
        );
    }
}

pub(super) fn run() {
    for retry in [false, true] {
        run_suite::<Sha256, Aes<16>, 16>(TLS13_AES_128_GCM_SHA256, retry);
        run_suite::<Sha384, Aes<32>, 32>(TLS13_AES_256_GCM_SHA384, retry);
        run_suite::<Sha256, ChaCha, 32>(TLS13_CHACHA20_POLY1305_SHA256, retry);
    }
}
