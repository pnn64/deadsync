//! Exercise CertificateRequest with the application's no-identity clients.
//! The Rustls peer checks the reply and decrypts handshake alerts.
use super::*;
use rustls::{
    DigitallySignedStruct, DistinguishedName, Error, ServerConnection, SignatureScheme,
    client::danger::HandshakeSignatureValid,
    pki_types::{CertificateDer, UnixTime},
    server::danger::{ClientCertVerified, ClientCertVerifier},
};
use std::io;

#[derive(Debug)]
struct Request {
    schemes: Vec<SignatureScheme>,
    names: Vec<DistinguishedName>,
    required: bool,
}
impl ClientCertVerifier for Request {
    fn client_auth_mandatory(&self) -> bool {
        self.required
    }
    fn root_hint_subjects(&self) -> &[DistinguishedName] {
        &self.names
    }
    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.schemes.clone()
    }
    fn verify_client_cert(
        &self,
        _: &CertificateDer<'_>,
        _: &[CertificateDer<'_>],
        _: UnixTime,
    ) -> Result<ClientCertVerified, Error> {
        panic!("client unexpectedly disclosed an identity")
    }
    fn verify_tls12_signature(
        &self,
        _: &[u8],
        _: &CertificateDer<'_>,
        _: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, Error> {
        panic!("unexpected client signature")
    }
    fn verify_tls13_signature(
        &self,
        _: &[u8],
        _: &CertificateDer<'_>,
        _: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, Error> {
        panic!("unexpected client signature")
    }
}

pub(super) fn peer(
    ca: &'static [u8],
    tls12: bool,
    schemes: &[u16],
    names: usize,
    required: bool,
) -> Arc<ServerConfig> {
    configured_peer(
        ca,
        tls12,
        schemes,
        names,
        required,
        rustls::crypto::aws_lc_rs::default_provider(),
    )
}

pub(super) fn request_peer(ca: &'static [u8], tls12: bool) -> Arc<ServerConfig> {
    configured_peer(
        ca,
        tls12,
        &[0x0403, 0x0804],
        1,
        false,
        flight::protected_provider(tls12, flight::Cipher::Aes256),
    )
}

fn configured_peer(
    ca: &'static [u8],
    tls12: bool,
    schemes: &[u16],
    names: usize,
    required: bool,
    provider: rustls::crypto::CryptoProvider,
) -> Arc<ServerConfig> {
    let mut store = rustls::RootCertStore::empty();
    store.add(CertificateDer::from(ca)).unwrap();
    let request = Request {
        schemes: schemes.iter().copied().map(SignatureScheme::from).collect(),
        names: store.subjects().into_iter().cycle().take(names).collect(),
        required,
    };
    let protocol = if tls12 {
        &version::TLS12
    } else {
        &version::TLS13
    };
    let mut cfg = ServerConfig::builder_with_provider(Arc::new(provider))
        .with_protocol_versions(&[protocol])
        .unwrap()
        .with_client_cert_verifier(Arc::new(request))
        .with_single_cert(
            vec![std::fs::read("leaf.der").unwrap().into()],
            rustls::pki_types::PrivatePkcs8KeyDer::from(std::fs::read("key.der").unwrap()).into(),
        )
        .unwrap();
    cfg.send_tls13_tickets = 0;
    Arc::new(cfg)
}

enum Edit<'a> {
    ChangeCipher(&'a [u8]),
    Post(&'a [&'a [u8]]),
}

struct Peer<'a> {
    conn: ServerConnection,
    response: Option<String>,
    client_share: Option<u8>,
    flight: io::Cursor<Vec<u8>>,
    edit: Option<Edit<'a>>,
    limit: usize,
}
impl Write for Peer<'_> {
    fn write(&mut self, data: &[u8]) -> io::Result<usize> {
        if self.response.is_some() {
            return Ok(data.len());
        }
        // For TLS 1.2 compare whether the client sent its public share
        // before rejecting the server. Do not retain the random key bytes.
        let mut records = data;
        while let [22, 3, 3, hi, lo, rest @ ..] = records {
            let Some((payload, tail)) =
                rest.split_at_checked(usize::from(u16::from_be_bytes([*hi, *lo])))
            else {
                break;
            };
            // The empty Certificate can share a record with ClientKeyExchange.
            let payload = payload
                .strip_prefix(&[11, 0, 0, 3, 0, 0, 0])
                .unwrap_or(payload);
            if let [16, 0, 0, m, len, public @ ..] = payload
                && public.len() == usize::from(*len)
                && public.len() + 1 == usize::from(*m)
            {
                self.client_share = Some(*len);
            }
            records = tail;
        }
        let n = self.conn.read_tls(&mut &data[..])?;
        match self.conn.process_new_packets() {
            Ok(state) if state.plaintext_bytes_to_read() > 0 => {
                let mut byte = [0];
                self.conn.reader().read_exact(&mut byte)?;
                if let Some(Edit::Post(records)) = self.edit {
                    self.edit = None;
                    // Queue the complete scripted flight even when its wire
                    // length exceeds the default server write buffer.
                    self.conn.set_buffer_limit(None);
                    flight::post(&mut self.conn, records)?;
                }
                self.conn.writer().write_all(&byte)?;
            }
            Ok(_) => (),
            Err(e) => self.response = Some(format!("{e:?}")),
        }
        Ok(n)
    }
    // A TCP socket can send the compatibility CCS and alert in one write.
    fn write_vectored(&mut self, data: &[io::IoSlice<'_>]) -> io::Result<usize> {
        let mut count = 0;
        for buf in data {
            let n = self.write(buf)?;
            count += n;
            if n < buf.len() || self.response.is_some() {
                break;
            }
        }
        Ok(count)
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}
impl Read for Peer<'_> {
    fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
        if self.flight.position() as usize == self.flight.get_ref().len() {
            self.flight.set_position(0);
            let bytes = self.flight.get_mut();
            bytes.clear();
            while self.conn.wants_write() {
                self.conn.write_tls(bytes)?;
            }
            flight::legacy(bytes);
            if let Some(Edit::ChangeCipher(records)) = self.edit {
                let mut at = 0;
                while at < bytes.len() {
                    if bytes[at] == 20 {
                        // Replace the server flight from CCS onward. Keep the
                        // real server running to read the client's fatal alert.
                        bytes.truncate(at);
                        bytes.extend(records);
                        self.edit = None;
                        break;
                    }
                    at += 5 + usize::from(u16::from_be_bytes([bytes[at + 3], bytes[at + 4]]));
                }
            }
        }
        let n = out.len().min(self.limit);
        self.flight.read(&mut out[..n])
    }
}
#[derive(Debug, PartialEq)]
pub(super) struct Observation {
    client: Result<(), (io::ErrorKind, String)>,
    server: Option<String>,
}
impl Observation {
    pub(super) fn rejected_with_alert(&self) -> bool {
        matches!(self.client, Err((io::ErrorKind::InvalidData, _)))
            && self
                .server
                .as_deref()
                .is_some_and(|s| s.starts_with("AlertReceived("))
    }

    pub(super) fn succeeded(&self) -> bool {
        self.client.is_ok() && self.server.is_none()
    }
}

pub(super) fn observe(client: &impl Client, cfg: &Arc<ServerConfig>, limit: usize) -> Observation {
    observe_host(client, cfg, limit, "localhost")
}

pub(super) fn observe_host(
    client: &impl Client,
    cfg: &Arc<ServerConfig>,
    limit: usize,
    host: &str,
) -> Observation {
    observe_kind(client, cfg, limit, host).0
}

pub(super) fn observe_kind(
    client: &impl Client,
    cfg: &Arc<ServerConfig>,
    limit: usize,
    host: &str,
) -> (Observation, Option<rustls::HandshakeKind>) {
    let (result, kind, _) = observe_exchange(client, cfg, limit, host);
    (result, kind)
}

// Only compare the public share for the TLS 1.2 key exchange fixtures.
// A server requiring a client certificate can stop accepting writes
// before the following ClientKeyExchange reaches the peer.
pub(super) fn observe_exchange(
    client: &impl Client,
    cfg: &Arc<ServerConfig>,
    limit: usize,
    host: &str,
) -> (Observation, Option<rustls::HandshakeKind>, Option<u8>) {
    let (result, io) = exchange(client, cfg, limit, host, None);
    (result, io.conn.handshake_kind(), io.client_share)
}

pub(super) fn observe_suite(
    client: &impl Client,
    cfg: &Arc<ServerConfig>,
) -> (Observation, Option<rustls::HandshakeKind>, u16) {
    let (result, io) = exchange(client, cfg, 16384, "localhost", None);
    (
        result,
        io.conn.handshake_kind(),
        io.conn.negotiated_cipher_suite().unwrap().suite().into(),
    )
}

pub(super) fn observe_ccs(
    client: &impl Client,
    cfg: &Arc<ServerConfig>,
    limit: usize,
    records: &[u8],
) -> (Observation, Option<rustls::HandshakeKind>) {
    let (result, io) = exchange(
        client,
        cfg,
        limit,
        "localhost",
        Some(Edit::ChangeCipher(records)),
    );
    assert!(io.edit.is_none());
    (result, io.conn.handshake_kind())
}

pub(super) fn observe_post(
    client: &impl Client,
    cfg: &Arc<ServerConfig>,
    limit: usize,
    records: &[&[u8]],
) -> Observation {
    let (result, io) = exchange(client, cfg, limit, "localhost", Some(Edit::Post(records)));
    assert!(io.edit.is_none());
    result
}

fn exchange<'a>(
    client: &impl Client,
    cfg: &Arc<ServerConfig>,
    limit: usize,
    host: &str,
    edit: Option<Edit<'a>>,
) -> (Observation, Peer<'a>) {
    let mut io = Peer {
        conn: ServerConnection::new(cfg.clone()).unwrap(),
        response: None,
        client_share: None,
        flight: io::Cursor::default(),
        edit,
        limit,
    };
    let result = client.open(host, &mut io).and_then(|mut s| {
        s.write_all(b"p")?;
        s.flush()?;
        let mut echo = [0];
        s.read_exact(&mut echo)?;
        assert_eq!(echo, *b"p");
        Ok(())
    });
    (
        Observation {
            client: result.map_err(|e| (e.kind(), e.to_string())),
            server: io.response.take(),
        },
        io,
    )
}

pub(super) fn check(ca: &'static [u8]) {
    let old = Reference::new(Some(ca), false);
    let new = Candidate::new(Some(ca), false);
    let mut count = 0;
    for legacy in [true, false] {
        for (schemes, names, required) in [
            (&[0x0403, 0x0804][..], 0, false),
            (&[0x0804], 1, true),
            (&[0x0807], 128, false),
            (&[0x0401], 1, false),
            (&[0x0203], 0, false),
            (&[0x0201, 0x0401, 0x0501, 0x0601], 1, false),
            (&[0x0401, 0x0804], 1, false),
            (&[0x0402], 1, false),
            (&[0x0303], 0, false),
            (&[0x0000], 0, false),
            (&[0x0904], 0, false),
            (&[0xfefe], 0, false),
            (&[], 0, false),
        ] {
            let config = peer(ca, legacy, schemes, names, required);
            for limit in [16384, 7] {
                let expected = observe(&old, &config, limit);
                let actual = observe(&new, &config, limit);
                assert_eq!(
                    actual, expected,
                    "TLS 1.2={legacy}, schemes={schemes:x?}, limit={limit}"
                );
                count += 1;
            }
        }
    }
    eprintln!("{count} certificate request comparisons passed");
}
