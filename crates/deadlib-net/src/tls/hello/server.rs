use super::*;
use Error::{KeyShare, Server};
use KeyShareError::*;
use ServerError::*;

// RFC 8446 section 4.1.3, SHA-256("HelloRetryRequest").
const RETRY: [u8; 32] = [
    0xcf, 0x21, 0xad, 0x74, 0xe5, 0x9a, 0x61, 0x11, 0xbe, 0x1d, 0x8c, 0x02, 0x1e, 0x65, 0xb8, 0x91,
    0xc2, 0xa2, 0x11, 0x16, 0x7a, 0xbb, 0x8c, 0x5e, 0x07, 0x9e, 0x09, 0xe2, 0xc8, 0xa8, 0x33, 0x9c,
];

#[derive(Default, Debug, PartialEq, Eq)]
pub struct Extensions {
    pub alpn: Option<ProtocolId>,
    pub sni: bool,
    pub status: bool,
    pub extended_master_secret: bool,
    pub ticket: bool,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Reply<'a> {
    Retry(Retry<'a>),
    Tls13 {
        suite: u16,
        share: Share<'a>,
        resumed: bool,
    },
    Tls12 {
        suite: u16,
        random: &'a [u8; 32],
        session: &'a [u8],
        extensions: Extensions,
    },
}

struct Reader<'a>(&'a [u8]);
impl<'a> Reader<'a> {
    fn message(kind: u8, input: &'a [u8]) -> Result<Self, Error> {
        let (msg, rest) = split_message(input)?;
        if msg[0] != kind {
            return Err(Error::Malformed);
        }
        if !rest.is_empty() {
            return Err(Error::Length);
        }
        Ok(Self(&msg[4..]))
    }
    fn take(&mut self, n: usize) -> Result<&'a [u8], Error> {
        let (part, rest) = self.0.split_at_checked(n).ok_or(Error::Length)?;
        self.0 = rest;
        Ok(part)
    }
    fn byte(&mut self) -> Result<u8, Error> {
        Ok(self.take(1)?[0])
    }
    fn word(&mut self) -> Result<u16, Error> {
        Ok(u16::from_be_bytes(self.take(2)?.try_into().unwrap()))
    }
    fn short(&mut self) -> Result<&'a [u8], Error> {
        let n = self.byte()?;
        self.take(n.into())
    }
    fn vector(&mut self) -> Result<&'a [u8], Error> {
        let n = self.word().map_err(|_| Error::MissingLength)?;
        self.take(n.into()).map_err(|_| Error::MessageTooShort)
    }
    fn named_group(&mut self) -> Result<u16, Error> {
        self.word().map_err(|_| KeyShare(MissingGroup))
    }
    fn version(&mut self) -> Result<u16, Error> {
        self.word().map_err(|_| Error::MissingVersion)
    }
    fn end(self) -> Result<(), Error> {
        if self.0.is_empty() {
            Ok(())
        } else {
            Err(Error::Length)
        }
    }

    fn random_session(&mut self) -> Result<(&'a [u8; 32], &'a [u8]), Error> {
        let random: &[u8; 32] = self
            .take(32)
            .map_err(|_| Server(MissingRandom))?
            .try_into()
            .unwrap();
        let n = self.byte().map_err(|_| Server(MissingByte))?;
        if n > 32 {
            return Err(Error::LongSession);
        }
        let session = self.take(n.into()).map_err(|_| Server(MissingSession))?;
        Ok((random, session))
    }

    fn suite_compression(&mut self) -> Result<(u16, u8), Error> {
        let suite = self.word().map_err(|_| Server(MissingSuite))?;
        let compression = self.byte().map_err(|_| Server(MissingCompression))?;
        Ok((suite, compression))
    }

    fn extensions(
        mut self,
        mut visit: impl FnMut(u16, &mut Reader<'a>) -> Result<(), Error>,
    ) -> Result<(), Error> {
        extension_list(
            self.vector()?,
            |e| e,
            |kind, data| {
                let mut field = Self(data);
                visit(kind, &mut field)?;
                field.end()
            },
        )?;
        self.end().map_err(|_| Error::TrailingHandshake)
    }

    fn field(&mut self) -> Result<(u16, &'a [u8]), Error> {
        let kind = self.word().map_err(|_| Error::MissingExtensionType)?;
        Ok((kind, self.vector()?))
    }
}

// Decode each field before checking duplicates. The ordinary offers fit
// in a single word plus one high ID (typically renegotiation_info).
pub(crate) fn extension_list<'a, E>(
    bytes: &'a [u8],
    error: fn(Error) -> E,
    mut visit: impl FnMut(u16, &'a [u8]) -> Result<(), E>,
) -> Result<(), E> {
    let mut list = Reader(bytes);
    let mut low = 0u64;
    let mut high = None;
    while !list.0.is_empty() {
        let (kind, data) = list.field().map_err(error)?;
        if kind < 64 {
            let bit = 1u64 << kind;
            if low & bit != 0 {
                return Err(error(Error::DuplicateExtension(kind)));
            }
            low |= bit;
        } else if let Some(first) = high {
            if first == kind {
                return Err(error(Error::DuplicateExtension(kind)));
            }
            visit(kind, data)?;
            if list.0.is_empty() {
                return Ok(());
            }
            return more_extensions(list, low, [first, kind], error, visit);
        } else {
            high = Some(kind);
        }
        visit(kind, data)?;
    }
    Ok(())
}

// Keep the full bitmap off the common path. All 16-bit IDs are tracked,
// including unknown extensions preceding a framing error.
#[inline(never)]
fn more_extensions<'a, E>(
    mut list: Reader<'a>,
    low: u64,
    high: [u16; 2],
    error: fn(Error) -> E,
    mut visit: impl FnMut(u16, &'a [u8]) -> Result<(), E>,
) -> Result<(), E> {
    let mut seen = [0u64; 1024];
    seen[0] = low;
    for kind in high {
        seen[usize::from(kind) / 64] |= 1u64 << (kind % 64);
    }
    while !list.0.is_empty() {
        let (kind, data) = list.field().map_err(error)?;
        let slot = &mut seen[usize::from(kind) / 64];
        let bit = 1u64 << (kind % 64);
        if *slot & bit != 0 {
            return Err(error(Error::DuplicateExtension(kind)));
        }
        *slot |= bit;
        visit(kind, data)?;
    }
    Ok(())
}

impl ClientHello<'_> {
    fn retry_request<'a>(
        &self,
        r: Reader<'a>,
        session: &[u8],
        suite: u16,
    ) -> Result<Reply<'a>, Error> {
        use RetryError::*;
        let mut retry = Retry {
            suite,
            group: None,
            cookie: None,
        };
        let mut version = None;
        let mut ech = false;
        r.extensions(|kind, v| {
            match kind {
                43 => version = Some(v.version()?),
                44 => {
                    let cookie = v.vector()?;
                    if cookie.is_empty() {
                        return Err(Error::EmptyValue);
                    }
                    retry.cookie = Some(cookie);
                }
                51 => retry.group = Some(v.named_group()?),
                0xfe0d => {
                    ech = true;
                    v.0 = &[];
                }
                _ => return Err(Error::Extension(kind)),
            }
            if !v.0.is_empty() {
                return Err(Error::Retry(Trailing));
            }
            Ok(())
        })
        .map_err(|e| match e {
            Error::Extension(_) => Error::Retry(UnknownExtension),
            other => other,
        })?;
        // Decode the entire request before evaluating the negotiated fields.
        if !self.suites.tls13 || self.retry.is_some() {
            return Err(Error::Retry(Unexpected));
        }
        // Rustls 0.23.49 treats a cookie as a change even when the group
        // repeats. A requested group still gets a fresh share in handshake.rs.
        if retry.cookie.is_none() {
            let Some(group) = retry.group else {
                return Err(Error::Retry(NoChange));
            };
            if self.shares.iter().any(|s| s.group == group) {
                return Err(Error::Retry(OfferedGroup));
            }
        }
        if session != self.session {
            return Err(Error::Retry(WrongSession));
        }
        if version != Some(0x304) {
            return Err(Error::Retry(UnsupportedVersion));
        }
        if !TLS13.contains(&suite) || !self.suites.contains(suite) {
            return Err(Error::Retry(UnofferedSuite));
        }
        if ech {
            return Err(Error::Retry(UnsolicitedEch));
        }
        if retry.group.is_some_and(|group| !GROUPS.contains(&group)) {
            return Err(Error::Retry(UnknownGroup));
        }
        Ok(Reply::Retry(retry))
    }

    /// Process one deframed ServerHello or HelloRetryRequest. The selected
    /// exchange must still validate the peer public key before deriving secrets.
    pub fn server<'a>(&self, input: &'a [u8]) -> Result<Reply<'a>, Error> {
        let mut r = Reader::message(2, input)?;
        let legacy = r.version()?;
        let (random, session) = r.random_session()?;
        let (suite, compression) = r.suite_compression()?;
        if *random == RETRY {
            if compression != 0 {
                return Err(Error::Retry(RetryError::Compression));
            }
            return self.retry_request(r, session, suite);
        }

        // A suite alone cannot determine the protocol. Decode both versions'
        // fields before checking the negotiated version, compression and offer.
        let mut fields = ServerFields::read::<false>(r, false)?;
        let selected = if legacy == 0x303 {
            fields.version.unwrap_or(legacy)
        } else {
            legacy
        };
        if (selected == 0x303 && !self.suites.tls12) || (selected == 0x304 && !self.suites.tls13) {
            return Err(Error::DisabledVersion);
        }
        if selected == 0x303 && fields.version.is_some() {
            return Err(Error::LegacyVersionExtension);
        }
        if !matches!(selected, 0x303 | 0x304) {
            return Err(Error::Version);
        }
        if compression != 0 {
            return Err(Error::Compression);
        }
        if fields.unknown
            || (fields.legacy.sni && self.dns.is_none())
            || (fields.legacy.ticket && !(self.suites.tls12 && self.resume.offers_ticket()))
        {
            return Err(Server(Unsolicited));
        }
        let selection = if let Some(index) = fields.identity {
            match self.resume {
                Resume::Tls13 { suite: old, .. } if self.offers_psk(old) => Some((old, index)),
                _ => return Err(Error::UnsolicitedPsk),
            }
        } else {
            None
        };
        if let Some(name) = fields.alpn {
            if self.alpn.wire().is_empty() {
                return Err(Error::Alpn(AlpnError::UnsolicitedHello));
            }
            if selected == 0x303 {
                fields.legacy.alpn = Some(self.alpn.select(name).ok_or(Error::Protocol)?);
            }
        }
        if fields.bad_format {
            return Err(Server(NoUncompressed));
        }
        let tls13 = TLS13.contains(&suite);
        if !self.suites.contains(suite) {
            return Err(Error::Suite);
        }
        if (selected == 0x304) != tls13 {
            return Err(Error::SuiteVersionMismatch);
        }
        if self.retry.is_some_and(|h| h.suite != suite) {
            return Err(Error::Retry(RetryError::ChangedSuite));
        }

        if tls13 {
            if fields.cleartext {
                return Err(Server(Cleartext));
            }
            let share = fields.share.ok_or(KeyShare(MissingShare))?;
            if !self.shares.iter().any(|s| s.group == share.group) {
                return Err(KeyShare(WrongGroup));
            }
            if let Some((old, index)) = selection {
                if hash_len(old) != hash_len(suite) {
                    return Err(Error::IncompatiblePsk);
                }
                if index != 0 {
                    return Err(Error::InvalidPskIndex);
                }
            }
            return Ok(Reply::Tls13 {
                suite,
                share,
                resumed: selection.is_some(),
            });
        }
        if self.suites.tls13 && random.ends_with(b"DOWNGRD\x01") {
            return Err(Error::Downgrade);
        }
        if matches!(self.resume, Resume::Disabled | Resume::Fresh)
            && !session.is_empty()
            && session == self.session
        {
            return Err(Error::Session);
        }
        if fields.share.is_some() || selection.is_some() {
            return Err(Server(Unsolicited));
        }
        Ok(Reply::Tls12 {
            suite,
            random,
            session,
            extensions: fields.legacy,
        })
    }

    fn selected_protocol<'a>(field: &mut Reader<'a>) -> Result<&'a [u8], Error> {
        use AlpnError::*;
        use Error::Alpn;
        let mut names = Reader(field.vector()?);
        if names.0.is_empty() {
            return Err(Alpn(EmptyList));
        }
        let name = names.short().map_err(|_| Error::MessageTooShort)?;
        if name.is_empty() {
            return Err(Error::EmptyValue);
        }
        if !names.0.is_empty() {
            return Err(Alpn(Multiple));
        }
        if !field.0.is_empty() {
            return Err(Error::TrailingExtension);
        }
        Ok(name)
    }

    pub fn encrypted(&self, input: &[u8]) -> Result<Extensions, Error> {
        self.encrypted_offer().read(self.alpn, input)
    }

    // Snapshot the actual last ClientHello. A retry can withdraw a PSK or
    // introduce a cookie. The client can reuse the retry buffer immediately.
    pub(crate) fn encrypted_offer(&self) -> EncryptedOffer {
        EncryptedOffer {
            sni: self.dns.is_some(),
            ticket: self.suites.tls12 && self.resume.offers_ticket(),
            psk: matches!(self.resume, Resume::Tls13 { suite, .. } if self.offers_psk(suite)),
            cookie: self.retry.is_some_and(|r| r.cookie.is_some()),
        }
    }
}

pub(crate) struct EncryptedOffer {
    sni: bool,
    ticket: bool,
    psk: bool,
    cookie: bool,
}

impl EncryptedOffer {
    pub(crate) fn read(&self, alpn: &Protocols, input: &[u8]) -> Result<Extensions, Error> {
        let r = Reader::message(8, input)?;
        // Most replies contain only SNI, ALPN or both. Skip the duplicate
        // bitmap only when the entire extension vector has a known layout.
        // Leave malformed and repeated fields to the general decoder.
        if let [hi, lo, list @ ..] = r.0
            && usize::from(u16::from_be_bytes([*hi, *lo])) == list.len()
        {
            let (sni, rest) = match list {
                [0, 0, 0, 0, rest @ ..] | [rest @ .., 0, 0, 0, 0] if self.sni => (true, rest),
                _ => (false, list),
            };
            match rest {
                [] => {
                    return Ok(Extensions {
                        sni,
                        ..Extensions::default()
                    });
                }
                [0, 16, a, b, data @ ..]
                    if usize::from(u16::from_be_bytes([*a, *b])) == data.len() =>
                {
                    let name = ClientHello::selected_protocol(&mut Reader(data))?;
                    if alpn.wire().is_empty() {
                        return Err(Server(UnsolicitedEncrypted));
                    }
                    let id = alpn.select(name).ok_or(Error::Protocol)?;
                    return Ok(Extensions {
                        sni,
                        alpn: Some(id),
                        ..Extensions::default()
                    });
                }
                _ => {}
            }
        }
        let mut fields = ServerFields::read::<true>(r, self.cookie)?;
        if fields.unknown
            || (fields.legacy.sni && !self.sni)
            || (fields.legacy.ticket && !self.ticket)
            || (fields.identity.is_some() && !self.psk)
            || (fields.alpn.is_some() && alpn.wire().is_empty())
        {
            return Err(Server(UnsolicitedEncrypted));
        }
        if fields.disallowed {
            return Err(Server(DisallowedEncrypted));
        }
        if let Some(name) = fields.alpn {
            fields.legacy.alpn = Some(alpn.select(name).ok_or(Error::Protocol)?);
        }
        Ok(fields.legacy)
    }
}

// DeadSync never offers ECH. Decode the framing of a retry configuration
// before rejecting it as unsolicited. No configuration is stored or used.
#[cold]
fn ech_configs(field: &mut Reader<'_>) -> Result<(), Error> {
    let mut list = Reader(field.vector()?);
    while !list.0.is_empty() {
        let version = list.word().map_err(|_| Server(MissingEchVersion))?;
        let mut config = Reader(list.vector()?);
        if version != 0xfe0d {
            continue;
        }
        config.byte().map_err(|_| Server(MissingByte))?;
        config.word().map_err(|_| Server(MissingKem))?;
        if config.vector()?.is_empty() {
            return Err(Error::EmptyValue);
        }
        let suites = config.vector()?;
        if suites.is_empty() {
            return Err(Server(EmptyHpkeSuites));
        }
        match suites.len() % 4 {
            0 => (),
            1 => return Err(Server(MissingKdf)),
            _ => return Err(Server(MissingAead)),
        }
        config.byte().map_err(|_| Server(MissingByte))?;
        let len = config.byte().map_err(|_| Server(MissingByte))?;
        let name = config
            .take(len.into())
            .map_err(|_| Error::MessageTooShort)?;
        if name.len() > 253 || !dns::labels(name.strip_suffix(b".").unwrap_or(name)) {
            return Err(Server(InvalidName));
        }
        let mut extra = Reader(config.vector()?);
        while !extra.0.is_empty() {
            extra.field()?;
        }
    }
    Ok(())
}

#[derive(Default)]
struct ServerFields<'a> {
    version: Option<u16>,
    share: Option<Share<'a>>,
    identity: Option<u16>,
    alpn: Option<&'a [u8]>,
    legacy: Extensions,
    bad_format: bool,
    cleartext: bool,
    disallowed: bool,
    unknown: bool,
}

impl<'a> ServerFields<'a> {
    fn read<const ENCRYPTED: bool>(r: Reader<'a>, cookie: bool) -> Result<Self, Error> {
        let mut fields = Self::default();
        if !ENCRYPTED && r.0.is_empty() {
            return Ok(fields);
        }
        r.extensions(|kind, v| {
            // These acknowledgements must be empty, even when unsolicited.
            if matches!(kind, 0 | 5 | 23 | 35 | 42) && !v.0.is_empty() {
                return Err(Server(TrailingEmpty));
            }
            match kind {
                43 => fields.version = Some(v.version()?),
                51 => {
                    let group = v.named_group()?;
                    let key = v.vector()?;
                    if key.is_empty() {
                        return Err(Error::EmptyValue);
                    }
                    fields.share = Some(Share { group, key });
                }
                41 => fields.identity = Some(v.word().map_err(|_| Error::MissingLength)?),
                // The reference ignores opaque acknowledgements of these
                // offered extensions when checking the TLS 1.3 cleartext list.
                10 | 13 | 45 => v.0 = &[],
                44 if ENCRYPTED && cookie => v.0 = &[],
                0xfe0d => {
                    ech_configs(v)?;
                    fields.unknown = true;
                }
                0 => fields.legacy.sni = true,
                5 => fields.legacy.status = true,
                16 => fields.alpn = Some(ClientHello::selected_protocol(v)?),
                23 => fields.legacy.extended_master_secret = true,
                35 => fields.legacy.ticket = true,
                11 | 0xff01 => {
                    let n = v.byte().map_err(|_| Server(MissingByte))?;
                    let data = v.take(n.into()).map_err(|_| Error::MessageTooShort)?;
                    if kind == 11 {
                        if data.is_empty() {
                            return Err(Server(EmptyFormats));
                        }
                        fields.bad_format = !data.contains(&0);
                    }
                }
                // The client never offers certificate types or a ticket
                // count hint, but their framing is checked before the offer.
                19 | 20 | 58 => {
                    v.byte().map_err(|_| {
                        Server(if kind == 58 {
                            MissingByte
                        } else {
                            MissingCertificateType
                        })
                    })?;
                    fields.unknown = true;
                }
                _ => {
                    fields.unknown = true;
                    v.0 = &[];
                }
            }
            if ENCRYPTED {
                fields.unknown |= kind == 0xff01;
                fields.disallowed |= matches!(kind, 11 | 23 | 35 | 41 | 43 | 51);
            } else {
                fields.cleartext |= matches!(kind, 0 | 5 | 11 | 16 | 23 | 35 | 0xff01);
            }
            if !v.0.is_empty() {
                return Err(Error::TrailingExtension);
            }
            Ok(())
        })
        .map_err(|e| {
            if !ENCRYPTED && e == Error::TrailingHandshake {
                Server(TrailingPayload)
            } else {
                e
            }
        })?;
        Ok(fields)
    }
}

// Check framing for a misplaced hello without negotiating it or accepting
// a second set of extensions. No offer or key material is required.
#[cold]
pub(crate) fn misplaced_hello(kind: u8, data: &[u8]) -> Result<(), Error> {
    let mut r = Reader(data);
    if kind == 8 {
        return ServerFields::read::<true>(r, false).map(|_| ());
    }
    r.version()?;
    r.random_session()?;
    r.suite_compression()?;
    ServerFields::read::<false>(r, false).map(|_| ())
}

#[cold]
pub(crate) fn client_fields(data: &[u8]) -> Result<&[u8], Error> {
    let mut r = Reader(data);
    r.version()?;
    r.random_session()?;
    Ok(r.0)
}
