//! Incoming TLS alerts. Keep the warning budget across key changes and
//! application reads. RFC 5246 section 7.2 and RFC 8446 section 6.
use super::{Cipher, Sender};
use std::{
    fmt,
    io::{self, Write},
};

#[derive(Default)]
pub(super) struct Alerts {
    warnings: u8,
}

pub(super) enum Action {
    Continue,
    Close,
}

impl Alerts {
    #[cold]
    pub(super) fn receive(
        &mut self,
        payload: &[u8],
        tls13: bool,
        established: bool,
        encrypted: bool,
    ) -> io::Result<Action> {
        use io::ErrorKind::InvalidData;
        let [level, code] = *payload else {
            let why = match payload {
                [] if !encrypted => "received corrupt message of type InvalidEmptyPayload",
                [] => "received corrupt message of type MissingData(\"AlertLevel\")",
                [_] => "received corrupt message of type MissingData(\"AlertDescription\")",
                _ => "received corrupt message of type TrailingData(\"AlertMessagePayload\")",
            };
            return Err(io::Error::new(InvalidData, Failure::Reject(why, 50, None)));
        };
        // A close is meaningful only on a traffic key and with a known level.
        // Before Finished, even a close notification cannot authenticate EOF.
        if established && encrypted && code == 0 && matches!(level, 1 | 2) {
            return Ok(Action::Close);
        }
        if level == 1 {
            if self.warnings == 4 {
                return Err(io::Error::new(
                    InvalidData,
                    "peer misbehaved: TooManyWarningAlertsReceived",
                ));
            }
            self.warnings += 1;
            if !tls13 || code == 90 {
                if code != 90 || cfg!(debug_assertions) {
                    deadlib_log::warn!(target: "rustls::common_state",
                        "TLS alert warning received: AlertMessagePayload {{ level: Warning, description: {} }}", Description(code));
                }
                return Ok(Action::Continue);
            }
        }
        let reply = match level {
            1 => Some(50), // disallowed TLS 1.3 warning
            2 => None,     // never answer a fatal alert with another alert
            _ => Some(47), // illegal alert level
        };
        Err(io::Error::new(InvalidData, Failure::Fatal { code, reply }))
    }
}

// Retain the common record and alert errors without formatting a string
// on the failure path. Both handshake and established I/O replay these.
pub(super) enum Terminal {
    Record(super::super::record::Error),
    Fixed(fn() -> io::Error),
    Reject(&'static str, u8),
    Fatal(u8, Option<u8>),
    UnexpectedHandshake(u8, &'static str),
    Other(io::ErrorKind, String),
}

impl Terminal {
    #[cold]
    pub(super) fn remember(err: &io::Error) -> Self {
        if let Some(cause) = err.get_ref() {
            if let Some(record) = cause.downcast_ref::<super::super::record::Error>() {
                return Self::Record(*record);
            }
            match cause.downcast_ref::<Failure>() {
                Some(Failure::Reject(_, _, Some(make))) => return Self::Fixed(*make),
                Some(Failure::Reject(reason, code, None)) => return Self::Reject(reason, *code),
                Some(Failure::Fatal { code, reply }) => return Self::Fatal(*code, *reply),
                Some(Failure::UnexpectedHandshake(ty, expected)) => {
                    return Self::UnexpectedHandshake(*ty, expected);
                }
                _ => {}
            }
        }
        Self::Other(err.kind(), err.to_string())
    }

    pub(super) fn error(&self) -> io::Error {
        match *self {
            Self::Fixed(make) => make(),
            Self::Record(record) => io::Error::new(io::ErrorKind::InvalidData, record),
            Self::Reject(reason, code) => reject(reason, code),
            Self::Fatal(code, reply) => {
                io::Error::new(io::ErrorKind::InvalidData, Failure::Fatal { code, reply })
            }
            Self::UnexpectedHandshake(ty, expected) => unexpected_handshake(ty, expected),
            Self::Other(kind, ref message) => io::Error::new(kind, message.clone()),
        }
    }
}

#[derive(Debug)]
enum Failure {
    Reject(&'static str, u8, Option<fn() -> io::Error>),
    WrongName(String),
    WrongKey {
        signature: &'static [u8],
        key: Box<[u8]>,
    },
    Purpose(super::x509::Purposes),
    Validity {
        now: u64,
        bound: u64,
    },
    DuplicateExtension(u16),
    UnexpectedHandshake(u8, &'static str),
    Fatal {
        code: u8,
        reply: Option<u8>,
    },
}
impl std::error::Error for Failure {}
impl fmt::Display for Failure {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match *self {
            Self::Reject(reason, ..) => f.write_str(reason),
            Self::WrongKey { signature, ref key } => write!(
                f,
                "invalid peer certificate: UnsupportedSignatureAlgorithmForPublicKeyContext {{ signature_algorithm_id: {signature:?}, public_key_algorithm_id: {key:?} }}"
            ),
            Self::WrongName(ref reason) => f.write_str(reason),
            Self::Purpose(ref ids) => write!(
                f,
                "invalid peer certificate: certificate does not allow extended key usage for server authentication, allows {ids}"
            ),
            Self::Validity { now, bound } if now > bound => write!(
                f,
                "invalid peer certificate: certificate expired: verification time {now} (UNIX), but certificate is not valid after {bound} ({} seconds ago)",
                now - bound
            ),
            Self::Validity { now, bound } => write!(
                f,
                "invalid peer certificate: certificate not valid yet: verification time {now} (UNIX), but certificate is not valid before {bound} ({} seconds in future)",
                bound - now
            ),
            Self::UnexpectedHandshake(ty, expected) => {
                f.write_str("received unexpected handshake message: got ")?;
                match ty {
                    0 => f.write_str("HelloRequest"),
                    1 => f.write_str("ClientHello"),
                    2 => f.write_str("ServerHello"),
                    3 => f.write_str("HelloVerifyRequest"),
                    4 => f.write_str("NewSessionTicket"),
                    5 => f.write_str("EndOfEarlyData"),
                    8 => f.write_str("EncryptedExtensions"),
                    11 => f.write_str("Certificate"),
                    12 => f.write_str("ServerKeyExchange"),
                    13 => f.write_str("CertificateRequest"),
                    14 => f.write_str("ServerHelloDone"),
                    15 => f.write_str("CertificateVerify"),
                    16 => f.write_str("ClientKeyExchange"),
                    20 => f.write_str("Finished"),
                    21 => f.write_str("CertificateURL"),
                    22 => f.write_str("CertificateStatus"),
                    24 => f.write_str("KeyUpdate"),
                    25 => f.write_str("CompressedCertificate"),
                    _ => write!(f, "HandshakeType({ty:#x})"),
                }?;
                write!(f, " when expecting {expected}")
            }
            Self::DuplicateExtension(ty) => write!(
                f,
                "received corrupt message of type DuplicateExtension({ty})"
            ),
            Self::Fatal { code, .. } => write!(f, "received fatal alert: {}", Description(code)),
        }
    }
}

#[cold]
pub(super) fn unexpected_handshake(ty: u8, expected: &'static str) -> io::Error {
    io::Error::new(
        io::ErrorKind::InvalidData,
        Failure::UnexpectedHandshake(ty, expected),
    )
}

#[cold]
pub(super) fn duplicate_extension(ty: u16) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, Failure::DuplicateExtension(ty))
}

// Keep the alert code on the original error. Once the alert has been
// handled, a fixed diagnostic needs only a zero-sized cause inside
// io::Error. This avoids allocating a second box for each later call.
macro_rules! fixed {
    ($message:literal, $code:expr $(,)?) => {{
        #[derive(Debug)]
        struct Reason;
        impl std::fmt::Display for Reason {
            fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str($message)
            }
        }
        impl std::error::Error for Reason {}
        alert::fixed_reject($message, $code, || {
            std::io::Error::new(std::io::ErrorKind::InvalidData, Reason)
        })
    }};
}
pub(super) use fixed;

#[cold]
pub(super) fn fixed_reject(reason: &'static str, code: u8, make: fn() -> io::Error) -> io::Error {
    io::Error::new(
        io::ErrorKind::InvalidData,
        Failure::Reject(reason, code, Some(make)),
    )
}

#[cold]
pub(super) fn reject(reason: &'static str, code: u8) -> io::Error {
    io::Error::new(
        io::ErrorKind::InvalidData,
        Failure::Reject(reason, code, None),
    )
}

// The record authenticated, but Finished did not match the transcript.
// A bad record tag uses a different alert and can evict a TLS 1.2 session.
#[cold]
pub(super) fn bad_finished() -> io::Error {
    reject("cannot decrypt peer's message", 51)
}

#[cold]
pub(super) fn unadvertised_signature() -> io::Error {
    reject(
        "peer misbehaved: SignedHandshakeWithUnadvertisedSigScheme",
        47,
    )
}

#[cold]
pub(super) fn handshake_signature(
    cert: &super::Certificate<'_>,
    scheme: u16,
    error: super::x509::Error,
) -> io::Error {
    if error != super::x509::Error::Unsupported {
        return proof(error);
    }
    let Some(signature) = super::x509::proof_algorithm(scheme) else {
        return unadvertised_signature();
    };
    let Ok(key) = cert.public_key_algorithm() else {
        return reject(BAD_ENCODING, 42);
    };
    io::Error::new(
        io::ErrorKind::InvalidData,
        Failure::WrongKey {
            signature,
            key: key.into(),
        },
    )
}

// A failed proof of possession has the same alert as a bad certificate
// signature. This error can occur before the TLS 1.2 key change or inside
// the encrypted TLS 1.3 handshake.
#[cold]
pub(super) fn proof(error: super::x509::Error) -> io::Error {
    match error {
        super::x509::Error::Signature => reject("invalid peer certificate: BadSignature", 51),
        other => super::cert_error(other),
    }
}

const BAD_ENCODING: &str = "invalid peer certificate: BadEncoding";
const ALGORITHM_MISMATCH: &str =
    "invalid peer certificate: Other(OtherError(SignatureAlgorithmMismatch))";
const INVALID_EXTENSION: &str =
    "invalid peer certificate: Other(OtherError(ExtensionValueInvalid))";

// Local import has no peer to alert. An unsupported version also fails
// the fallback for a v1 anchor, which has no explicit version field.
#[cold]
pub(super) fn root(error: super::x509::Error) -> io::Error {
    use super::x509::Error::*;
    #[derive(Debug)]
    struct ImportError(&'static str);
    impl std::error::Error for ImportError {}
    impl fmt::Display for ImportError {
        fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            f.write_str(self.0)
        }
    }
    let reason = match error {
        Der | Version => BAD_ENCODING,
        AlgorithmMismatch => ALGORITHM_MISMATCH,
        DuplicateExtension => INVALID_EXTENSION,
        other => return super::cert_error(other),
    };
    io::Error::new(io::ErrorKind::InvalidData, ImportError(reason))
}

// Only errors from a peer certificate use these alerts. Importing local
// roots and parsing the caller's host name never trigger a wire response.
#[cold]
pub(super) fn certificate(error: super::x509::Error, now: u64) -> io::Error {
    use super::x509::Error::*;
    match error {
        UnknownIssuer => reject("invalid peer certificate: UnknownIssuer", 48),
        Der => reject(BAD_ENCODING, 42),
        Signature => proof(error),
        InvalidValidity => reject("invalid peer certificate: Expired", 45),
        AlgorithmMismatch => reject(ALGORITHM_MISMATCH, 46),
        Version => reject(
            "invalid peer certificate: Other(OtherError(UnsupportedCertVersion))",
            46,
        ),
        DuplicateExtension => reject(INVALID_EXTENSION, 46),
        Expired(bound) | NotYetValid(bound) => {
            io::Error::new(io::ErrorKind::InvalidData, Failure::Validity { now, bound })
        }
        CaAsLeaf => reject(
            "invalid peer certificate: Other(OtherError(CaUsedAsEndEntity))",
            46,
        ),
        LeafAsCa => reject(
            "invalid peer certificate: Other(OtherError(EndEntityUsedAsCa))",
            46,
        ),
        EmptyUsage => reject(
            "invalid peer certificate: Other(OtherError(EmptyEkuExtension))",
            46,
        ),
        CriticalExtension => reject(
            "invalid peer certificate: Other(OtherError(UnsupportedCriticalExtension))",
            46,
        ),
        Constraint => reject(
            "invalid peer certificate: Other(OtherError(NameConstraintViolation))",
            46,
        ),
        PathLength => reject(
            "invalid peer certificate: Other(OtherError(PathLenConstraintViolated))",
            46,
        ),
        other => super::cert_error(other),
    }
}

#[cold]
pub(super) fn purpose(ids: super::x509::Purposes) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, Failure::Purpose(ids))
}

#[cold]
pub(super) fn wrong_name(reason: String) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, Failure::WrongName(reason))
}

// A response is best effort. Preserve the protocol error even if the peer
// already closed the socket. The caller selects the current *write* epoch,
// which can differ from the read epoch during a TLS 1.2 handshake.
#[cold]
pub(super) fn reply(err: &io::Error) -> Option<u8> {
    use super::super::record::Error as RecordError;
    let cause = err.get_ref()?;
    if let Some(failure) = cause.downcast_ref::<Failure>() {
        return match failure {
            Failure::Reject(_, code, _) => Some(*code),
            Failure::DuplicateExtension(_) => Some(47),
            Failure::UnexpectedHandshake(..) => Some(10),
            Failure::WrongName(_) => Some(42),
            Failure::WrongKey { .. } => Some(51),
            Failure::Purpose(_) => Some(43),
            Failure::Validity { .. } => Some(45),
            Failure::Fatal { reply, .. } => *reply,
        };
    }
    // Preserve the typed decryption error for TLS 1.2 session eviction.
    match cause.downcast_ref::<RecordError>()? {
        RecordError::BadTag => Some(20),
        RecordError::TooLong => Some(22),
        RecordError::ProtectedCcs => Some(10),
        _ => None,
    }
}

// Keep the already encoded suffix only when the last handshake write
// stalls. This avoids retaining the handshake keys just to finish an alert.
#[derive(Debug)]
pub(super) struct Partial {
    pub error: io::Error,
    pub bytes: Vec<u8>,
}
impl fmt::Display for Partial {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.error.fmt(f)
    }
}
impl std::error::Error for Partial {}

#[cold]
fn send(io: &mut impl Write, bytes: &[u8], error: io::Error) -> io::Error {
    let n = io.write(bytes).unwrap_or(0);
    let _ = io.flush();
    if n >= bytes.len() {
        return error;
    }
    io::Error::new(
        error.kind(),
        Partial {
            error,
            bytes: bytes[n..].to_vec(),
        },
    )
}

#[cold]
pub(super) fn plain(io: &mut impl Write, err: io::Error) -> io::Error {
    match reply(&err) {
        Some(code) => send(io, &[21, 3, 3, 0, 2, 2, code], err),
        None => err,
    }
}

#[cold]
pub(super) fn protected<C: Cipher>(
    io: &mut impl Write,
    tx: &mut Sender<C>,
    code: u8,
    ccs: bool,
    err: io::Error,
) -> io::Error {
    let mut buf = [0; 48];
    let start = if ccs {
        buf[..6].copy_from_slice(super::wire::CCS);
        6
    } else {
        0
    };
    if let Ok(packet) = tx.seal(21, &[2, code], &mut buf[start..]) {
        let n = packet.len();
        return send(io, &buf[..start + n], err);
    }
    err
}

// Use the diagnostic names exposed by the existing HTTP and WSS transports.
// Format only if a caller actually displays the error or enables warnings.
struct Description(u8);
impl fmt::Display for Description {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self.0 {
            0 => "CloseNotify",
            10 => "UnexpectedMessage",
            20 => "BadRecordMac",
            21 => "DecryptionFailed",
            22 => "RecordOverflow",
            30 => "DecompressionFailure",
            40 => "HandshakeFailure",
            41 => "NoCertificate",
            42 => "BadCertificate",
            43 => "UnsupportedCertificate",
            44 => "CertificateRevoked",
            45 => "CertificateExpired",
            46 => "CertificateUnknown",
            47 => "IllegalParameter",
            48 => "UnknownCA",
            49 => "AccessDenied",
            50 => "DecodeError",
            51 => "DecryptError",
            60 => "ExportRestriction",
            70 => "ProtocolVersion",
            71 => "InsufficientSecurity",
            80 => "InternalError",
            86 => "InappropriateFallback",
            90 => "UserCanceled",
            100 => "NoRenegotiation",
            109 => "MissingExtension",
            110 => "UnsupportedExtension",
            111 => "CertificateUnobtainable",
            112 => "UnrecognisedName",
            113 => "BadCertificateStatusResponse",
            114 => "BadCertificateHashValue",
            115 => "UnknownPSKIdentity",
            116 => "CertificateRequired",
            120 => "NoApplicationProtocol",
            121 => "EncryptedClientHelloRequired",
            value => return write!(f, "AlertDescription({value:#x})"),
        })
    }
}
