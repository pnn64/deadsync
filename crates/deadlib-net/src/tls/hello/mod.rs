//! TLS handshake messages for DeadSync's dual TLS 1.3 / TLS 1.2 TCP offer.
//! Inputs and outputs include handshake headers and exclude record framing.
mod client;
#[path = "../dns.rs"]
mod dns;
pub(crate) mod server;
pub use server::Reply;
#[cfg(test)]
mod tests;

pub const HYBRID: u16 = 0x11ec;
pub const P384: u16 = 24;
pub const X25519: u16 = 29;
pub const P256: u16 = 23;
const GROUPS: [u16; 4] = [HYBRID, P384, X25519, P256];
const TLS13: [u16; 3] = [0x1302, 0x1301, 0x1303];
const TLS12: [u16; 6] = [0xc02c, 0xc02b, 0xcca9, 0xc030, 0xc02f, 0xcca8];

#[derive(Debug, PartialEq, Eq)]
pub enum Error {
    ShortBuffer,
    Length,
    Malformed,
    Version,
    DisabledVersion,
    MissingVersion,
    Server(ServerError),
    LegacyVersionExtension,
    SuiteVersionMismatch,
    Session,
    LongSession,
    Compression,
    Suite,
    Group,
    KeyShare(KeyShareError),
    MissingLength,
    MissingExtensionType,
    MessageTooShort,
    EmptyValue,
    TrailingExtension,
    TrailingHandshake,
    Extension(u16),
    DuplicateExtension(u16),
    Retry(RetryError),
    InvalidOffer,
    Protocol,
    Alpn(AlpnError),
    Psk,
    UnsolicitedPsk,
    IncompatiblePsk,
    InvalidPskIndex,
    Downgrade,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Share<'a> {
    pub group: u16,
    pub key: &'a [u8],
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Retry<'a> {
    pub suite: u16,
    pub group: Option<u16>,
    pub cookie: Option<&'a [u8]>,
}

#[derive(Clone, Copy)]
pub enum Resume<'a> {
    Disabled,
    Fresh,
    /// Empty ticket means cached session-ID resumption.
    Tls12(&'a [u8]),
    Tls13 {
        ticket: &'a [u8],
        age: u32,
        suite: u16,
        binder: &'a [u8],
    },
}

impl Resume<'_> {
    fn offers_ticket(&self) -> bool {
        matches!(self, Self::Fresh | Self::Tls12(_))
    }
}

#[derive(Debug, PartialEq, Eq)]
pub enum ServerError {
    MissingRandom,
    MissingByte,
    MissingSession,
    MissingSuite,
    MissingCompression,
    MissingCertificateType,
    MissingEchVersion,
    MissingKem,
    MissingKdf,
    MissingAead,
    EmptyHpkeSuites,
    InvalidName,
    UnsolicitedEncrypted,
    DisallowedEncrypted,
    TrailingPayload,
    TrailingEmpty,
    EmptyFormats,
    NoUncompressed,
    Unsolicited,
    Cleartext,
}

#[derive(Debug, PartialEq, Eq)]
pub enum AlpnError {
    EmptyList,
    Multiple,
    UnsolicitedHello,
}

#[derive(Debug, PartialEq, Eq)]
pub enum KeyShareError {
    MissingGroup,
    MissingShare,
    WrongGroup,
}

#[derive(Debug, PartialEq, Eq)]
pub enum RetryError {
    Compression,
    Trailing,
    NoChange,
    OfferedGroup,
    UnknownGroup,
    Unexpected,
    UnknownExtension,
    UnsolicitedEch,
    WrongSession,
    UnsupportedVersion,
    UnofferedSuite,
    ChangedSuite,
}

/// Offset of the first name byte in the immutable offer. The preceding
/// length byte reserves zero, and the complete list fits in a u16.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ProtocolId(std::num::NonZeroU16);

/// Validated, length-prefixed ALPN names in client preference order.
/// Share one immutable encoding across retries, connections and streams.
#[derive(Clone, Default)]
pub struct Protocols(Option<std::sync::Arc<[u8]>>);

impl Protocols {
    pub fn new(names: &[&[u8]]) -> Result<Self, Error> {
        if names.is_empty() {
            return Ok(Self::default());
        }
        let mut size = 0;
        for name in names {
            if name.is_empty() {
                return Err(Error::Protocol);
            }
            if name.len() > u8::MAX as usize {
                return Err(Error::Length);
            }
            size += name.len() + 1;
            if size + 2 > u16::MAX as usize {
                return Err(Error::Length);
            }
        }
        let mut bytes = Vec::with_capacity(size);
        for name in names {
            bytes.push(name.len() as u8);
            bytes.extend_from_slice(name);
        }
        Ok(Self(Some(bytes.into())))
    }

    pub fn wire(&self) -> &[u8] {
        self.0.as_deref().unwrap_or_default()
    }

    pub fn select(&self, selected: &[u8]) -> Option<ProtocolId> {
        let list = self.wire();
        let mut at = 0;
        while let Some(&len) = list.get(at) {
            let start = at + 1;
            at = start + usize::from(len);
            if &list[start..at] == selected {
                return std::num::NonZeroU16::new(start as u16).map(ProtocolId);
            }
        }
        None
    }

    pub fn get(&self, id: Option<ProtocolId>) -> Option<&[u8]> {
        let at = usize::from(id?.0.get());
        let list = self.wire();
        list.get(at..at + usize::from(*list.get(at - 1)?))
    }
}

/// Encode the suite vector once per configuration, including its length
/// and the renegotiation signal when TLS 1.2 is enabled.
pub struct Suites {
    wire: [u8; 22],
    len: u8,
    tls12: bool,
    pub(crate) tls13: bool,
}

impl Suites {
    pub const DEFAULT: Self = {
        let mut out = Self {
            wire: [0; 22],
            len: 2,
            tls12: true,
            tls13: true,
        };
        let mut i = 0;
        while i < TLS13.len() {
            out.push(TLS13[i]);
            i += 1;
        }
        i = 0;
        while i < TLS12.len() {
            out.push(TLS12[i]);
            i += 1;
        }
        out.push(255);
        out.wire[1] = out.len - 2;
        out
    };

    pub(crate) fn new(ids: &[u16]) -> Option<Self> {
        if ids.is_empty() || ids.len() > TLS12.len() + TLS13.len() {
            return None;
        }
        let mut out = Self {
            wire: [0; 22],
            len: 2,
            tls12: false,
            tls13: false,
        };
        for (i, &id) in ids.iter().enumerate() {
            if ids[..i].contains(&id) {
                return None;
            }
            if TLS13.contains(&id) {
                out.tls13 = true;
            } else if TLS12.contains(&id) {
                out.tls12 = true;
            } else {
                return None;
            }
            out.push(id);
        }
        if out.tls12 {
            out.push(255);
        }
        out.wire[1] = out.len - 2;
        Some(out)
    }
    const fn push(&mut self, id: u16) {
        let start = self.len as usize;
        let [hi, lo] = id.to_be_bytes();
        self.wire[start] = hi;
        self.wire[start + 1] = lo;
        self.len += 2;
    }
    fn contains(&self, suite: u16) -> bool {
        let end = usize::from(self.len) - 2 * usize::from(self.tls12);
        self.wire[2..end]
            .as_chunks::<2>()
            .0
            .contains(&suite.to_be_bytes())
    }
}

pub struct ClientHello<'a> {
    pub suites: &'a Suites,
    pub random: &'a [u8; 32],
    pub session: &'a [u8],
    pub seed: u16,
    /// A validated ASCII DNS name. Use None for IP addresses and disabled SNI.
    pub dns: Option<&'a str>,
    pub alpn: &'a Protocols,
    /// In provider preference order. The initial default is hybrid plus P-384.
    pub shares: &'a [Share<'a>],
    pub resume: Resume<'a>,
    pub retry: Option<Retry<'a>>,
}

impl ClientHello<'_> {
    // A retry can withdraw a ticket even while we retain its cached state.
    fn offers_psk(&self, suite: u16) -> bool {
        self.retry
            .is_none_or(|retry| hash_len(retry.suite) == hash_len(suite))
    }
}

fn hash_len(suite: u16) -> usize {
    if suite == 0x1302 { 48 } else { 32 }
}

/// Split one complete handshake message from a reassembled flight. Return
/// its four-byte header as part of the message for transcript hashing.
pub fn split_message(input: &[u8]) -> Result<(&[u8], &[u8]), Error> {
    let [_, h, m, l, ..] = input else {
        return Err(Error::Length);
    };
    let len = u32::from_be_bytes([0, *h, *m, *l]) as usize;
    input.split_at_checked(len + 4).ok_or(Error::Length)
}
