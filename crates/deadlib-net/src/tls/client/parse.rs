//! Bounded readers for the TLS server flight and session tickets.
use super::*;

mod client_hello;

// Optional messages are consumed by the caller before checking the
// next required type. Keep the alternatives for the peer diagnostic.
#[derive(Clone, Copy)]
pub(super) enum Expected {
    ServerHello { allow_retry: bool },
    EncryptedExtensions,
    Certificate { allow_request: bool },
    ServerKeyExchange { allow_status: bool },
    ServerHelloDone,
    CertificateVerify,
    NewSessionTicket,
    Finished,
}

impl Expected {
    #[inline]
    pub(super) fn body(self, msg: &[u8], tls12: bool) -> Result<&[u8]> {
        let kind = match self {
            Self::ServerHello { .. } => 2,
            Self::NewSessionTicket => 4,
            Self::EncryptedExtensions => 8,
            Self::Certificate { .. } => 11,
            Self::ServerKeyExchange { .. } => 12,
            Self::ServerHelloDone => 14,
            Self::CertificateVerify => 15,
            Self::Finished => 20,
        };
        let (header, data) = msg
            .split_first_chunk::<4>()
            .ok_or_else(|| invalid("missing handshake header"))?;
        if header[0] != kind {
            return Err(self.unexpected(msg, tls12));
        }
        Ok(data)
    }

    #[cold]
    fn unexpected(self, msg: &[u8], tls12: bool) -> io::Error {
        if let Err(err) = misplaced(msg, tls12) {
            return err;
        }
        let expected = match self {
            Self::ServerHello { allow_retry: true } => "ServerHello or HelloRetryRequest",
            Self::ServerHello { allow_retry: false } => "ServerHello",
            Self::EncryptedExtensions => "EncryptedExtensions",
            Self::Certificate {
                allow_request: true,
            } => "Certificate or CertificateRequest",
            Self::Certificate {
                allow_request: false,
            } => "Certificate",
            Self::ServerKeyExchange { allow_status: true } => {
                "ServerKeyExchange or CertificateStatus"
            }
            Self::ServerKeyExchange {
                allow_status: false,
            } => "ServerKeyExchange",
            Self::ServerHelloDone => "ServerHelloDone",
            Self::CertificateVerify => "CertificateVerify",
            Self::NewSessionTicket => "NewSessionTicket",
            Self::Finished => "Finished",
        };
        alert::unexpected_handshake(msg[0], expected)
    }
}

const TRAILING_HANDSHAKE: &str =
    r#"received corrupt message of type TrailingData("HandshakeMessagePayload")"#;

fn payload24<'a>(input: &mut &'a [u8], certificate_list: bool) -> Result<&'a [u8]> {
    let ([a, b, c], rest) = input.split_first_chunk().ok_or_else(|| {
        alert::reject(r#"received corrupt message of type MissingData("u24")"#, 50)
    })?;
    let len = u32::from_be_bytes([0, *a, *b, *c]) as usize;
    // Check the list limit before the available bytes, even if the
    // enclosing handshake is too short to contain the declared list.
    if certificate_list && len > 65536 {
        return Err(alert::reject(
            "received corrupt message of type CertificatePayloadTooLarge",
            50,
        ));
    }
    let (payload, tail) = rest
        .split_at_checked(len)
        .ok_or_else(|| alert::reject("received corrupt message of type MessageTooShort", 50))?;
    *input = tail;
    Ok(payload)
}

// TLS 1.2 puts the status in its own handshake. TLS 1.3 carries the same
// structure in the status_request extension on a certificate entry.
pub(super) fn certificate_status(data: &[u8], tls12: bool) -> Result<()> {
    let Some((&ty, mut rest)) = data.split_first() else {
        return Err(alert::reject(
            r#"received corrupt message of type MissingData("CertificateStatusType")"#,
            50,
        ));
    };
    if ty != 1 {
        return Err(alert::reject(
            "received corrupt message of type InvalidCertificateStatusType",
            50,
        ));
    }
    if payload24(&mut rest, false)?.is_empty() {
        return Err(alert::reject(
            r#"received corrupt message of type IllegalEmptyList("PayloadU24")"#,
            50,
        ));
    }
    if !rest.is_empty() {
        return Err(alert::reject(
            if tls12 {
                TRAILING_HANDSHAKE
            } else {
                r#"received corrupt message of type TrailingData("CertificateExtensions")"#
            },
            50,
        ));
    }
    Ok(())
}

fn entry<'a>(list: &mut &'a [u8], tls12: bool) -> Result<&'a [u8]> {
    let der = payload24(list, false)?;
    if !tls12 {
        let mut extensions = vector(list, false)?;
        // Only status_request is permitted. A second well-framed extension
        // must be a duplicate or unknown, so no extension bitmap is needed.
        let mut seen = false;
        while !extensions.is_empty() {
            let (ty, data) = extension(&mut extensions)?;
            if ty != 5 {
                return Err(alert::reject(
                    "received corrupt message of type UnknownCertificateExtension",
                    50,
                ));
            }
            if seen {
                return Err(alert::duplicate_extension(ty));
            }
            certificate_status(data, false)?;
            seen = true;
        }
    }
    Ok(der)
}

// CertificateVerify may arrive after a timeout. The chain was verified
// before reading the proof. Reborrow its leaf from the unchanged message
// without repeating the chain lookup or consulting the clock a second time.
pub(super) fn verified_leaf(mut data: &[u8]) -> Result<Certificate<'_>> {
    vector(&mut data, true)?;
    let mut list = payload24(&mut data, true)?;
    Certificate::parse(entry(&mut list, false)?).map_err(cert_error)
}

pub(super) fn certificate<'a>(
    data: &'a [u8],
    client: &Client<'_>,
    tls12: bool,
) -> Result<Certificate<'a>> {
    certificate_entries(data, tls12)?.verify(client)
}

// TLS 1.2 checks the framing of the whole server flight before verifying
// the chain and signed parameters. Keep only slices into Certificate.
pub(super) struct Chain<'a> {
    first: Option<&'a [u8]>,
    inline: [&'a [u8]; 6],
    len: usize,
    extra: Vec<&'a [u8]>,
}

pub(super) fn certificate_entries(mut data: &[u8], tls12: bool) -> Result<Chain<'_>> {
    let has_context = !tls12 && !vector(&mut data, true)?.is_empty();
    let mut list = payload24(&mut data, true)?;
    let first = if list.is_empty() {
        None
    } else {
        Some(entry(&mut list, tls12)?)
    };
    // Most peers send only a leaf and one or two intermediates. Keep those
    // references inline. Longer unordered lists must still be searched in full.
    let mut inline: [&[u8]; 6] = [&[]; 6];
    let mut len = 0;
    while !list.is_empty() && len < inline.len() {
        inline[len] = entry(&mut list, tls12)?;
        len += 1;
    }
    let mut extra = Vec::new();
    if !list.is_empty() {
        extra.reserve_exact(inline.len() * 2);
        extra.extend_from_slice(&inline);
        while !list.is_empty() {
            extra.push(entry(&mut list, tls12)?);
        }
    }
    // Finish decoding all entries before applying context and X.509
    // checks. A malformed later entry takes precedence over invalid DER.
    if !data.is_empty() {
        return Err(alert::reject(TRAILING_HANDSHAKE, 50));
    }
    if has_context {
        return Err(alert::reject(
            "received corrupt message of type InvalidCertRequest",
            50,
        ));
    }
    Ok(Chain {
        first,
        inline,
        len,
        extra,
    })
}

impl<'a> Chain<'a> {
    pub(super) fn verify(self, client: &Client<'_>) -> Result<Certificate<'a>> {
        let chain = if self.extra.is_empty() {
            &self.inline[..self.len]
        } else {
            &self.extra[..]
        };
        let first = self
            .first
            .ok_or_else(|| invalid("peer sent no certificates"))?;
        let time = current_time(client.clock)?;
        let leaf = Certificate::parse(first).map_err(|e| alert::certificate(e, time))?;
        leaf.verify_with(client.host, time, chain, client.trust)
            .map_err(|e| match e {
                x509::Error::Name => alert::wrong_name(leaf.name_error(client.host)),
                x509::Error::Usage(position) => x509::Purposes::from_chain(&leaf, chain, position)
                    .map(alert::purpose)
                    .unwrap_or_else(|| {
                        alert::reject("invalid peer certificate: InvalidPurpose", 43)
                    }),
                other => alert::certificate(other, time),
            })?;
        Ok(leaf)
    }
}

fn signature_list(data: &[u8]) -> Result<()> {
    if data.is_empty() {
        return Err(alert::reject(
            "received corrupt message of type NoSignatureSchemes",
            50,
        ));
    }
    if !data.len().is_multiple_of(2) {
        return Err(alert::reject(
            "received corrupt message of type MissingData(\"SignatureScheme\")",
            50,
        ));
    }
    Ok(())
}

// No client identity is configured. Validate the authority list without
// retaining any of the peer's distinguished names.
fn authorities(input: &mut &[u8]) -> Result<()> {
    let mut names = vector(input, false)?;
    while !names.is_empty() {
        if vector(&mut names, false)?.is_empty() {
            return Err(alert::reject(
                "received corrupt message of type IllegalEmptyValue",
                50,
            ));
        }
    }
    Ok(())
}

pub(super) fn request12(mut data: &[u8]) -> Result<()> {
    if vector(&mut data, true)?.is_empty() {
        return Err(alert::reject(
            r#"received corrupt message of type IllegalEmptyList("ClientCertificateTypes")"#,
            50,
        ));
    }
    signature_list(vector(&mut data, false)?)?;
    authorities(&mut data)?;
    if !data.is_empty() {
        return Err(alert::reject(TRAILING_HANDSHAKE, 50));
    }
    Ok(())
}

// The application has no private key. Before sending an empty Certificate,
// check that the request could be used for a TLS 1.3 CertificateVerify.
pub(super) fn request(data: &[u8]) -> Result<()> {
    let (context, compatible) = request_fields(data)?;
    if !context.is_empty() {
        return Err(alert::reject(
            "received corrupt message of type InvalidCertRequest",
            50,
        ));
    }
    if !compatible {
        return Err(alert::reject(
            "peer is incompatible: NoCertificateRequestSignatureSchemesInCommon",
            40,
        ));
    }
    Ok(())
}

// Out-of-order requests still need framing checks. Only an expected
// request can reach the context and signature policy above.
fn request_fields(mut data: &[u8]) -> Result<(&[u8], bool)> {
    let context = vector(&mut data, true)?;
    let mut compatible = false;
    extensions(vector(&mut data, false)?, |ty, mut value| {
        match ty {
            13 => {
                let list = vector(&mut value, false)?;
                signature_list(list)?;
                // Skip hash IDs 0..=3 (through SHA-224) and signature IDs
                // 0..=2 (anonymous, RSA-PKCS1, DSA). As in Rustls, extensions
                // to the scheme registry outside those ranges are allowed
                // here. Server signature verification is separate.
                compatible = list
                    .as_chunks::<2>()
                    .0
                    .iter()
                    .any(|&[hash, sign]| hash > 3 && sign > 2);
            }
            27 => {
                // Compression is irrelevant to our empty response, but the
                // peer must still send a nonempty vector of two-byte IDs.
                let ids = vector(&mut value, true)?;
                if ids.is_empty() {
                    return Err(alert::reject(
                        r#"received corrupt message of type IllegalEmptyList("CertificateCompressionAlgorithms")"#,
                        50,
                    ));
                }
                if !ids.len().is_multiple_of(2) {
                    return Err(alert::reject(
                        r#"received corrupt message of type MissingData("CertificateCompressionAlgorithm")"#,
                        50,
                    ));
                }
            }
            47 => authorities(&mut value)?,
            _ => return Ok(()),
        }
        if !value.is_empty() {
            return Err(alert::reject(
                r#"received corrupt message of type TrailingData("CertificateRequestExtensions")"#,
                50,
            ));
        }
        Ok(())
    })?;
    if !data.is_empty() {
        return Err(alert::reject(TRAILING_HANDSHAKE, 50));
    }
    Ok((context, compatible))
}

pub(super) struct NewTicket<'a> {
    pub lifetime: u32,
    pub add: u32,
    pub nonce: &'a [u8],
    pub id: &'a [u8],
}

#[cold]
pub(super) fn missing_exchange() -> io::Error {
    alert::reject("received corrupt message of type MissingKeyExchange", 50)
}

// TLS 1.2 decodes the signature as part of the key exchange. TLS 1.3
// reports the individual field that failed in CertificateVerify.
pub(super) fn signature(body: &[u8], tls12: bool) -> Result<(u16, &[u8])> {
    x509::proof_parts(body).ok_or_else(|| {
        let reason = match body {
            _ if tls12 => return missing_exchange(),
            [] | [_] => r#"received corrupt message of type MissingData("SignatureScheme")"#,
            [_, _] | [_, _, _] => MISSING_WORD,
            [_, _, hi, lo, data @ ..]
                if data.len() < usize::from(u16::from_be_bytes([*hi, *lo])) =>
            {
                "received corrupt message of type MessageTooShort"
            }
            _ => TRAILING_HANDSHAKE,
        };
        alert::reject(reason, 50)
    })
}

const TICKET_WEEK: u32 = 7 * 86400;
const MISSING_WORD: &str = "received corrupt message of type MissingData(\"u16\")";
const MISSING_LONG: &str = "received corrupt message of type MissingData(\"u32\")";

// Borrow handshake fields directly, including certificate and ticket extensions.
fn vector<'a>(input: &mut &'a [u8], short: bool) -> Result<&'a [u8]> {
    let len = if short {
        let (&len, tail) = input.split_first().ok_or_else(|| {
            alert::reject("received corrupt message of type MissingData(\"u8\")", 50)
        })?;
        *input = tail;
        usize::from(len)
    } else {
        let (len, tail) = input
            .split_first_chunk()
            .ok_or_else(|| alert::reject(MISSING_WORD, 50))?;
        *input = tail;
        usize::from(u16::from_be_bytes(*len))
    };
    let (value, tail) = input
        .split_at_checked(len)
        .ok_or_else(|| alert::reject("received corrupt message of type MessageTooShort", 50))?;
    *input = tail;
    Ok(value)
}

fn extension<'a>(input: &mut &'a [u8]) -> Result<(u16, &'a [u8])> {
    let (ty, tail) = input.split_first_chunk().ok_or_else(|| {
        alert::reject(
            "received corrupt message of type MissingData(\"ExtensionType\")",
            50,
        )
    })?;
    *input = tail;
    Ok((u16::from_be_bytes(*ty), vector(input, false)?))
}

fn check_ticket_extension(ty: u16, data: &[u8]) -> Result<()> {
    // EarlyData is a four-byte maximum. This client never sends early data.
    if ty == 42 {
        match data.len() {
            4 => (),
            0..=3 => return Err(alert::reject(MISSING_LONG, 50)),
            _ => {
                return Err(alert::reject(
                    "received corrupt message of type TrailingData(\"NewSessionTicketExtensions\")",
                    50,
                ));
            }
        }
    }
    Ok(())
}

fn extensions(list: &[u8], visit: impl FnMut(u16, &[u8]) -> Result<()>) -> Result<()> {
    hello::server::extension_list(list, protocol, visit)
}

// TLS 1.2 permits an empty ticket and has no nonce or extensions.
pub(super) fn ticket12(data: &[u8]) -> Result<(&[u8], u32)> {
    let (lifetime, mut tail) = data
        .split_first_chunk()
        .ok_or_else(|| alert::reject(MISSING_LONG, 50))?;
    let id = vector(&mut tail, false)?;
    if !tail.is_empty() {
        return Err(alert::reject(TRAILING_HANDSHAKE, 50));
    }
    Ok((id, u32::from_be_bytes(*lifetime)))
}

pub(super) fn ticket(mut data: &[u8]) -> Result<NewTicket<'_>> {
    let (fixed, tail) = data
        .split_first_chunk::<8>()
        .ok_or_else(|| alert::reject(MISSING_LONG, 50))?;
    data = tail;
    let lifetime = u32::from_be_bytes(fixed[..4].try_into().unwrap());
    let add = u32::from_be_bytes(fixed[4..].try_into().unwrap());
    let nonce = vector(&mut data, true)?;
    let id = vector(&mut data, false)?;
    if id.is_empty() {
        return Err(alert::reject(
            "received corrupt message of type EmptyTicketValue",
            50,
        ));
    }
    extensions(vector(&mut data, false)?, check_ticket_extension)?;
    if !data.is_empty() {
        return Err(alert::reject(TRAILING_HANDSHAKE, 50));
    }
    Ok(NewTicket {
        // Preserve the pinned client's zero sentinel for Ticket::valid.
        lifetime: lifetime.min(TICKET_WEEK),
        add,
        nonce,
        id,
    })
}

pub(super) fn server_done(body: &[u8]) -> Result<()> {
    if !body.is_empty() {
        return Err(alert::reject(
            r#"received corrupt message of type TrailingData("ServerHelloDone")"#,
            50,
        ));
    }
    Ok(())
}

pub(super) fn key_update(body: &[u8]) -> Result<u8> {
    match body {
        [value] => Ok(*value),
        [] => Err(alert::reject(
            r#"received corrupt message of type MissingData("KeyUpdateRequest")"#,
            50,
        )),
        _ => Err(alert::reject(TRAILING_HANDSHAKE, 50)),
    }
}

// Decode framing before reporting an unexpected message. Never verify,
// apply or retain data from this message.
#[cold]
pub(super) fn misplaced(msg: &[u8], tls12: bool) -> Result<()> {
    let data = &msg[4..];
    match msg[0] {
        1 => client_hello::check(data)?,
        2 | 8 => hello::server::misplaced_hello(msg[0], data).map_err(protocol)?,
        4 if tls12 => {
            ticket12(data)?;
        }
        4 => {
            ticket(data)?;
        }
        5 if !data.is_empty() => {
            return Err(alert::reject(
                r#"received corrupt message of type TrailingData("EndOfEarlyData")"#,
                50,
            ));
        }
        6 => {
            return Err(alert::reject(
                r#"received corrupt message of type UnexpectedMessage("HelloRetryRequest")"#,
                50,
            ));
        }
        11 => {
            let mut tail = data;
            if !tls12 {
                vector(&mut tail, true)?;
            }
            let mut list = payload24(&mut tail, true)?;
            while !list.is_empty() {
                entry(&mut list, tls12)?;
            }
            if !tail.is_empty() {
                return Err(alert::reject(TRAILING_HANDSHAKE, 50));
            }
        }
        13 if tls12 => request12(data)?,
        13 => {
            request_fields(data)?;
        }
        14 => server_done(data)?,
        15 => {
            signature(data, false)?;
        }
        22 => certificate_status(data, true)?,
        24 => {
            key_update(data)?;
        }
        25 => {
            if data.len() < 2 {
                return Err(alert::reject(
                    r#"received corrupt message of type MissingData("CertificateCompressionAlgorithm")"#,
                    50,
                ));
            }
            let mut tail = data.get(5..).ok_or_else(|| {
                alert::reject(r#"received corrupt message of type MissingData("u24")"#, 50)
            })?;
            payload24(&mut tail, false)?;
            if !tail.is_empty() {
                return Err(alert::reject(TRAILING_HANDSHAKE, 50));
            }
        }
        254 => {
            return Err(alert::reject(
                r#"received corrupt message of type UnexpectedMessage("MessageHash")"#,
                50,
            ));
        }
        _ => (),
    }
    Ok(())
}
