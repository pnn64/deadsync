//! Blocking TLS 1.2 and 1.3 client under comparison. Allow application data
//! only after authenticating the server and exchanging both Finished messages.
mod alert;
mod connector;
#[allow(unused_imports)]
pub use connector::{Connection, Connector, ConnectorBuilder};
mod events;
mod handshake;
mod parse;
mod sessions;
mod stream;
#[cfg(test)]
mod tests;
mod tls12;
mod wire;

use super::{
    hello::{self, ClientHello, Reply, Resume, Share},
    mlkem768, p256, p384,
    record::{Aes, ChaCha, Cipher, Receiver, Sender, Version::Tls13},
    schedule::{Application, ScheduleHash, Secret, Transcript},
    x509::{self, Anchor, Certificate},
    x25519,
};
use deadlib_hash::{Sha256, Sha384};
use std::{
    collections::VecDeque,
    io::{self, Read, Result, Write},
    sync::{Arc, Mutex},
    time::{SystemTime, UNIX_EPOCH},
};
pub use stream::Stream;
use wire::Wire;

fn invalid(msg: impl Into<String>) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, msg.into())
}
fn cert_error(e: x509::Error) -> io::Error {
    invalid(format!("TLS authentication: {e:?}"))
}
#[cold]
fn retry_error(e: hello::RetryError) -> io::Error {
    use hello::RetryError::*;
    let reason = match e {
        Compression => {
            return alert::reject(
                "received corrupt message of type UnsupportedCompression",
                50,
            );
        }
        Trailing => {
            return alert::reject(
                r#"received corrupt message of type TrailingData("HelloRetryRequestExtensions")"#,
                50,
            );
        }
        UnknownExtension => {
            return alert::reject(
                "received corrupt message of type UnknownHelloRetryRequestExtension",
                110,
            );
        }
        UnsolicitedEch => {
            return alert::reject(
                "peer misbehaved: IllegalHelloRetryRequestWithInvalidEch",
                110,
            );
        }
        Unexpected => {
            return alert::reject(
                "received unexpected handshake message: got HelloRetryRequest when expecting ServerHello",
                10,
            );
        }
        NoChange => "peer misbehaved: IllegalHelloRetryRequestWithNoChanges",
        OfferedGroup => "peer misbehaved: IllegalHelloRetryRequestWithOfferedGroup",
        UnknownGroup => "peer misbehaved: IllegalHelloRetryRequestWithUnofferedNamedGroup",
        WrongSession => "peer misbehaved: IllegalHelloRetryRequestWithWrongSessionId",
        UnsupportedVersion => "peer misbehaved: IllegalHelloRetryRequestWithUnsupportedVersion",
        UnofferedSuite => "peer misbehaved: IllegalHelloRetryRequestWithUnofferedCipherSuite",
        ChangedSuite => "peer misbehaved: SelectedDifferentCipherSuiteAfterRetry",
    };
    alert::reject(reason, 47)
}

#[cold]
fn server_error(e: hello::ServerError) -> io::Error {
    use hello::ServerError::*;
    let reason = match e {
        MissingCertificateType => {
            r#"received corrupt message of type MissingData("CertificateType")"#
        }
        MissingEchVersion => r#"received corrupt message of type MissingData("EchVersion")"#,
        MissingKem => r#"received corrupt message of type MissingData("HpkeKem")"#,
        MissingKdf => r#"received corrupt message of type MissingData("HpkeKdf")"#,
        MissingAead => r#"received corrupt message of type MissingData("HpkeAead")"#,
        EmptyHpkeSuites => {
            r#"received corrupt message of type IllegalEmptyList("HpkeSymmetricCipherSuites")"#
        }
        InvalidName => "received corrupt message of type InvalidServerName",
        UnsolicitedEncrypted => {
            return alert::reject("peer misbehaved: UnsolicitedEncryptedExtension", 110);
        }
        DisallowedEncrypted => {
            return alert::reject("peer misbehaved: DisallowedEncryptedExtension", 110);
        }
        MissingRandom => r#"received corrupt message of type MissingData("Random")"#,
        MissingByte => r#"received corrupt message of type MissingData("u8")"#,
        MissingSession => r#"received corrupt message of type MissingData("SessionID")"#,
        MissingSuite => r#"received corrupt message of type MissingData("CipherSuite")"#,
        MissingCompression => r#"received corrupt message of type MissingData("Compression")"#,
        TrailingPayload => r#"received corrupt message of type TrailingData("ServerHelloPayload")"#,
        TrailingEmpty => r#"received corrupt message of type TrailingData("Empty")"#,
        EmptyFormats => r#"received corrupt message of type IllegalEmptyList("ECPointFormats")"#,
        NoUncompressed => {
            return alert::reject(
                "peer misbehaved: ServerHelloMustOfferUncompressedEcPoints",
                40,
            );
        }
        Unsolicited => {
            return alert::reject("peer misbehaved: UnsolicitedServerHelloExtension", 110);
        }
        Cleartext => return alert::reject("peer misbehaved: UnexpectedCleartextExtension", 110),
    };
    alert::reject(reason, 50)
}

#[cold]
fn protocol(e: hello::Error) -> io::Error {
    use hello::{
        AlpnError::*,
        Error::{Alpn, KeyShare, Protocol},
        KeyShareError::*,
    };
    match e {
        hello::Error::DuplicateExtension(kind) => alert::duplicate_extension(kind),
        KeyShare(MissingGroup) => alert::reject(
            r#"received corrupt message of type MissingData("NamedGroup")"#,
            50,
        ),
        KeyShare(MissingShare) => alert::reject("peer misbehaved: MissingKeyShare", 109),
        KeyShare(WrongGroup) => alert::reject("peer misbehaved: WrongGroupForKeyShare", 47),
        hello::Error::Retry(reason) => retry_error(reason),
        hello::Error::Server(reason) => server_error(reason),
        hello::Error::Downgrade => alert::reject(
            "peer misbehaved: AttemptedDowngradeToTls12WhenTls13IsSupported",
            47,
        ),
        hello::Error::Session => {
            alert::reject("peer misbehaved: ServerEchoedCompatibilitySessionId", 47)
        }
        hello::Error::LongSession => alert::reject(
            r#"received corrupt message of type TrailingData("SessionID")"#,
            50,
        ),
        hello::Error::MissingExtensionType => alert::reject(
            r#"received corrupt message of type MissingData("ExtensionType")"#,
            50,
        ),
        hello::Error::MissingVersion => alert::reject(
            r#"received corrupt message of type MissingData("ProtocolVersion")"#,
            50,
        ),
        hello::Error::TrailingHandshake => alert::reject(
            r#"received corrupt message of type TrailingData("HandshakeMessagePayload")"#,
            50,
        ),
        hello::Error::DisabledVersion => alert::reject(
            "peer is incompatible: ServerTlsVersionIsDisabledByOurConfig",
            70,
        ),
        hello::Error::Version => {
            alert::reject("peer is incompatible: ServerDoesNotSupportTls12Or13", 70)
        }
        hello::Error::Compression => {
            alert::reject("peer misbehaved: SelectedUnofferedCompression", 47)
        }
        hello::Error::Suite => alert::reject("peer misbehaved: SelectedUnofferedCipherSuite", 40),
        hello::Error::LegacyVersionExtension => alert::reject(
            "peer misbehaved: SelectedTls12UsingTls13VersionExtension",
            47,
        ),
        hello::Error::SuiteVersionMismatch => {
            alert::reject("peer misbehaved: SelectedUnusableCipherSuiteForVersion", 47)
        }
        Protocol => alert::reject("peer misbehaved: SelectedUnofferedApplicationProtocol", 47),
        hello::Error::IncompatiblePsk => alert::reject(
            "peer misbehaved: ResumptionOfferedWithIncompatibleCipherSuite",
            47,
        ),
        hello::Error::InvalidPskIndex => alert::reject("peer misbehaved: SelectedInvalidPsk", 47),
        hello::Error::UnsolicitedPsk | Alpn(UnsolicitedHello) => {
            server_error(hello::ServerError::Unsolicited)
        }
        hello::Error::MissingLength => {
            alert::reject(r#"received corrupt message of type MissingData("u16")"#, 50)
        }
        hello::Error::MessageTooShort => {
            alert::reject("received corrupt message of type MessageTooShort", 50)
        }
        Alpn(EmptyList) => alert::reject(
            r#"received corrupt message of type IllegalEmptyList("ProtocolNames")"#,
            50,
        ),
        hello::Error::EmptyValue => {
            alert::reject("received corrupt message of type IllegalEmptyValue", 50)
        }
        Alpn(Multiple) => alert::reject(
            r#"received corrupt message of type TrailingData("SingleProtocolName")"#,
            50,
        ),
        hello::Error::TrailingExtension => alert::reject(
            r#"received corrupt message of type TrailingData("ServerExtensions")"#,
            50,
        ),
        _ => invalid(format!("TLS negotiation: {e:?}")),
    }
}
type Clock = Arc<dyn Fn() -> Option<u64> + Send + Sync>;

fn current_time(clock: Option<&Clock>) -> Result<u64> {
    match clock {
        Some(clock) => clock().ok_or_else(|| invalid("failed to get current time")),
        None => now(),
    }
}

fn now() -> Result<u64> {
    Ok(SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(io::Error::other)?
        .as_secs())
}

// Keep resumption secrets bound to one immutable name, trust store and
// ALPN policy. Taking a ticket removes it even when the handshake fails.
#[derive(Default)]
struct Cache {
    // The last authenticated TLS 1.3 group survives ticket expiry and TLS 1.2.
    hint: Option<u16>,
    tickets: VecDeque<Ticket>,
    session: Option<tls12::Session>,
}

// Reserve the resumption offer when opening the connection. In particular,
// two streams that have not yet performed I/O must not share a ticket.
struct Prepared {
    plaintext: stream::Pending,
    mode: wire::HandshakeIo,
    ticket: Option<Ticket>,
    session: Option<tls12::Session>,
    initial: Option<handshake::Initial>,
    at: u64,
    paused: Option<handshake::Paused>,
}

pub struct Client<'a> {
    host: &'a str,
    trust: x509::Trust<'a>,
    suites: &'a hello::Suites,
    clock: Option<&'a Clock>,
    enable_sni: bool,
    alpn: hello::Protocols,
    cache: Option<Arc<sessions::Hosts>>,
}
impl<'a> Client<'a> {
    pub fn new(host: &'a str, anchors: &'a [Anchor<'a>], alpn: &[&[u8]], resume: bool) -> Self {
        Self {
            host,
            clock: None,
            suites: &hello::Suites::DEFAULT,
            trust: x509::Trust::borrowed(anchors),
            enable_sni: true,
            alpn: hello::Protocols::new(alpn).expect("invalid test protocol list"),
            cache: resume.then(Arc::default),
        }
    }

    pub fn connect<S: Read + Write>(&self, transport: S) -> Result<Stream<S>> {
        handshake::start(self, transport, &mut Some(self.prepare()?))
    }

    fn prepare(&self) -> Result<Prepared> {
        let mut at = 0;
        let mut ticket = None;
        let mut session = None;
        let mut hint = None;
        if let Some(cache) = &self.cache {
            cache.lookup(self.host, |cache| {
                hint = cache.hint;
                ticket = cache.tickets.pop_back();
                if ticket.is_none() {
                    session = cache.session.clone();
                }
            });
            // Call application code only after releasing the cache lock.
            // A missing time skips this offer. A selected TLS 1.3 ticket
            // stays consumed and cannot fall back to a TLS 1.2 session.
            if ticket.is_some() || session.is_some() {
                match current_time(self.clock) {
                    Ok(time) => {
                        at = time;
                        ticket = ticket.filter(|t| t.valid(time));
                        session = session.filter(|s| s.valid(time));
                    }
                    Err(e) => {
                        deadlib_log::debug!(
                            target: "rustls::client::hs",
                            "Could not get current time: {e}"
                        );
                        ticket = None;
                        session = None;
                    }
                }
            }
        }
        events::session(self.host, ticket.is_some() || session.is_some());
        Ok(Prepared {
            plaintext: stream::Pending::default(),
            mode: wire::HandshakeIo::Immediate,
            ticket,
            session,
            initial: Some(handshake::Initial::new(hint, self.suites.tls13)?),
            at,
            paused: None,
        })
    }
}

// Stateful servers commonly send 32-byte identities. Store those inside
// the existing ring. Recycle an evicted opaque ticket only at the same
// size, so an unusually large ticket cannot pin memory for a small one.
enum Identity {
    Inline { bytes: [u8; 32], len: u8 },
    Opaque(Box<[u8]>),
}
impl Identity {
    fn new(id: &[u8], previous: Option<Self>) -> Self {
        if id.len() <= 32 {
            let mut bytes = [0; 32];
            bytes[..id.len()].copy_from_slice(id);
            Self::Inline {
                bytes,
                len: id.len() as u8,
            }
        } else if let Some(Self::Opaque(mut bytes)) = previous
            && bytes.len() == id.len()
        {
            bytes.copy_from_slice(id);
            Self::Opaque(bytes)
        } else {
            Self::Opaque(id.into())
        }
    }
    fn bytes(&self) -> &[u8] {
        match self {
            Self::Inline { bytes, len } => &bytes[..usize::from(*len)],
            Self::Opaque(bytes) => bytes,
        }
    }
}

impl Cache {
    fn insert(&mut self, parsed: parse::NewTicket<'_>, key: Psk, issued: u64, suite: u16) {
        const LIMIT: usize = 8;
        let tickets = &mut self.tickets;
        if tickets.capacity() == 0 {
            tickets.reserve_exact(LIMIT);
        }
        let previous = if tickets.len() == LIMIT {
            tickets.pop_front().map(|t| t.identity)
        } else {
            None
        };
        tickets.push_back(Ticket {
            key,
            issued,
            identity: Identity::new(parsed.id, previous),
            lifetime: parsed.lifetime,
            add: parsed.add,
            suite,
        });
    }
}

struct Ticket {
    key: Psk,
    identity: Identity,
    issued: u64,
    lifetime: u32,
    add: u32,
    suite: u16,
}
impl Ticket {
    fn valid(&self, at: u64) -> bool {
        // Rustls 0.23.49 treats zero as no explicit expiry. All tickets
        // are still single-use and subject to normal cache eviction.
        self.lifetime == 0 || at.saturating_sub(self.issued) <= u64::from(self.lifetime)
    }
    fn offer(&self, at: u64) -> Resume<'_> {
        // Clamp elapsed milliseconds before adding the wrapping age offset.
        let age = at
            .saturating_sub(self.issued)
            .saturating_mul(1000)
            .min(u64::from(u32::MAX)) as u32;
        Resume::Tls13 {
            ticket: self.identity.bytes(),
            age: age.wrapping_add(self.add),
            suite: self.suite,
            binder: match self.key {
                Psk::Short(_) => &[0; 32],
                Psk::Long(_) => &[0; 48],
            },
        }
    }
}
enum Psk {
    Short(Secret<Sha256>),
    Long(Secret<Sha384>),
}
trait Hash: ScheduleHash {
    fn as_psk(key: &Psk) -> Option<&Secret<Self>>;
    fn wrap(key: Secret<Self>) -> Psk;
}
impl Hash for Sha256 {
    fn as_psk(key: &Psk) -> Option<&Secret<Self>> {
        if let Psk::Short(k) = key {
            Some(k)
        } else {
            None
        }
    }
    fn wrap(key: Secret<Self>) -> Psk {
        Psk::Short(key)
    }
}
impl Hash for Sha384 {
    fn as_psk(key: &Psk) -> Option<&Secret<Self>> {
        if let Psk::Long(k) = key {
            Some(k)
        } else {
            None
        }
    }
    fn wrap(key: Secret<Self>) -> Psk {
        Psk::Long(key)
    }
}

fn sender<H: Hash, C: Cipher, const N: usize>(secret: &Secret<H>) -> Result<Sender<C>> {
    let keys = secret.record_keys::<N>();
    Sender::new(Tls13, &keys.key, keys.iv, 0).ok_or_else(|| invalid("unsupported record cipher"))
}
fn receiver<H: Hash, C: Cipher, const N: usize>(secret: &Secret<H>) -> Result<Receiver<C>> {
    let keys = secret.record_keys::<N>();
    Receiver::new(Tls13, &keys.key, keys.iv, 0).ok_or_else(|| invalid("unsupported record cipher"))
}
