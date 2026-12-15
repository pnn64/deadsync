//! Borrowed X.509 server authentication. Use verify_server for trust decisions.
//! Parsing and checking individual signatures are independent operations.
mod der;
mod ed25519;
mod mldsa;
mod names;
#[allow(unused_imports)]
pub(super) use names::server_name;
mod path;
mod rsa;
mod validity;
#[allow(unused_imports)]
pub use path::{Anchor, ROOTS};
#[allow(unused_imports)]
pub(crate) use path::{OwnedAnchor, Trust};
#[allow(unused_imports)]
pub(crate) use validity::Purposes;
#[cfg(test)]
mod tests;

use super::{p256, p384, p521};
use deadlib_hash::{Sha256, Sha384, sha512};
use der::Reader;

#[derive(Debug, PartialEq, Eq)]
pub enum Error {
    Der,
    Version,
    AlgorithmMismatch,
    CriticalExtension,
    DuplicateExtension,
    Unsupported,
    Signature,
    InvalidValidity,
    NotYetValid(u64),
    Expired(u64),
    CaAsLeaf,
    LeafAsCa,
    PathLength,
    EmptyUsage,
    // Zero denotes the leaf. Positive values index the original peer
    // certificate list, independent of the order used to build the path.
    Usage(usize),
    Constraint,
    Name,
    UnknownIssuer,
    Depth,
    Budget,
}

#[derive(Default)]
pub struct Extensions<'a> {
    pub usage: Option<&'a [u8]>,
    pub names: Option<&'a [u8]>,
    pub basic: Option<&'a [u8]>,
    pub constraints: Option<&'a [u8]>,
    pub distribution: Option<&'a [u8]>,
    pub extended_usage: Option<&'a [u8]>,
    pub timestamps: Option<&'a [u8]>,
}

impl<'a> Extensions<'a> {
    fn parse<const ANCHOR: bool>(&mut self, input: &'a [u8]) -> Result<(), Error> {
        let mut list = Reader(Reader(input).only(0x30)?);
        while !list.0.is_empty() {
            let mut field = Reader(list.take(0x30)?);
            let id = field.take(6)?;
            let critical = if field.0.first() == Some(&1) {
                match field.take(1)? {
                    [0] => false,
                    [255] => true,
                    _ => return Err(Error::Der),
                }
            } else {
                false
            };
            let value = field.only(4)?;
            let (slot, tag) = match id {
                [85, 29, 15] => (&mut self.usage, 0),
                [85, 29, 17] => (&mut self.names, 0x30),
                [85, 29, 19] => (&mut self.basic, 0x30),
                [85, 29, 30] => (&mut self.constraints, 0x30),
                [85, 29, 31] => (&mut self.distribution, 0x30),
                [85, 29, 37] => (&mut self.extended_usage, 0x30),
                [43, 6, 1, 4, 1, 0xd6, 0x79, 2, 4, 2] => (&mut self.timestamps, 4),
                _ if critical && !ANCHOR => return Err(Error::CriticalExtension),
                _ => continue,
            };
            if slot.is_some() {
                return Err(Error::DuplicateExtension);
            }
            *slot = Some(if tag == 0 {
                value
            } else {
                Reader(value).only(tag)?
            });
        }
        Ok(())
    }
}

pub struct Certificate<'a> {
    pub signed: &'a [u8],
    pub signature_algorithm: &'a [u8],
    pub signature: &'a [u8],
    pub serial: &'a [u8],
    pub issuer: &'a [u8],
    pub validity: &'a [u8],
    pub subject: &'a [u8],
    pub spki: &'a [u8],
    pub extensions: Extensions<'a>,
}

/// DigitallySigned must consume the remainder of either handshake message.
pub(crate) fn proof_parts(body: &[u8]) -> Option<(u16, &[u8])> {
    let [a, b, hi, lo, signature @ ..] = body else {
        return None;
    };
    (signature.len() == usize::from(u16::from_be_bytes([*hi, *lo])))
        .then_some((u16::from_be_bytes([*a, *b]), signature))
}

// DER AlgorithmIdentifier contents for diagnostics when an advertised
// signature scheme is incompatible with the server's public key.
pub(crate) fn proof_algorithm(scheme: u16) -> Option<&'static [u8]> {
    // RFC 4055 RSASSA-PSS, the same SHA-2 digest for MGF1 and the
    // signature, with a salt as long as the hash output.
    const fn pss(id: u8) -> [u8; 65] {
        [
            6,
            9,
            42,
            134,
            72,
            134,
            247,
            13,
            1,
            1,
            10,
            48,
            52,
            160,
            15,
            48,
            13,
            6,
            9,
            96,
            134,
            72,
            1,
            101,
            3,
            4,
            2,
            id,
            5,
            0,
            161,
            28,
            48,
            26,
            6,
            9,
            42,
            134,
            72,
            134,
            247,
            13,
            1,
            1,
            8,
            48,
            13,
            6,
            9,
            96,
            134,
            72,
            1,
            101,
            3,
            4,
            2,
            id,
            5,
            0,
            162,
            3,
            2,
            1,
            16 * (id + 1),
        ]
    }
    const PSS: [[u8; 65]; 3] = [pss(1), pss(2), pss(3)];
    match scheme {
        0x0403 => Some(&[6, 8, 42, 134, 72, 206, 61, 4, 3, 2]),
        0x0503 => Some(&[6, 8, 42, 134, 72, 206, 61, 4, 3, 3]),
        0x0603 => Some(&[6, 8, 42, 134, 72, 206, 61, 4, 3, 4]),
        0x0804..=0x0806 => Some(&PSS[usize::from(scheme - 0x0804)]),
        0x0807 => Some(ed25519::ALGORITHM),
        0x0904 => Some(&[6, 9, 96, 134, 72, 1, 101, 3, 4, 3, 17]),
        0x0905 => Some(&[6, 9, 96, 134, 72, 1, 101, 3, 4, 3, 18]),
        0x0906 => Some(&[6, 9, 96, 134, 72, 1, 101, 3, 4, 3, 19]),
        _ => None,
    }
}

impl<'a> Certificate<'a> {
    pub fn parse(input: &'a [u8]) -> Result<Self, Error> {
        Self::decode::<false>(input)
    }

    fn decode<const ANCHOR: bool>(input: &'a [u8]) -> Result<Self, Error> {
        let mut outer = Reader(Reader(input).only(0x30)?);
        let (signed, body) = outer.encoded(0x30)?;
        let signature_algorithm = outer.take(0x30)?;
        let signature = outer.bits()?;
        outer.end()?;
        let mut tbs = Reader(body);
        // The default version is v1. Accept this only when importing an
        // explicitly trusted root. v1 has neither extensions nor unique IDs.
        let v1 = ANCHOR && tbs.0.first() == Some(&2);
        if !v1 && tbs.take(0xa0)? != [2, 1, 2] {
            return Err(Error::Version);
        }
        // WebPKI accepts non-positive and overlong serials on input.
        let serial = tbs.take(2)?;
        if tbs.take(0x30)? != signature_algorithm && !v1 {
            return Err(Error::AlgorithmMismatch);
        }
        let issuer = tbs.take(0x30)?;
        let validity = tbs.take(0x30)?;
        let subject = tbs.take(0x30)?;
        let (spki, _) = tbs.encoded(0x30)?;
        let mut extensions = Extensions::default();
        if v1 {
            tbs.end()?;
        } else if !tbs.0.is_empty() {
            extensions.parse::<ANCHOR>(tbs.only(0xa3)?)?;
        }
        Ok(Self {
            signed,
            signature_algorithm,
            signature,
            serial,
            issuer,
            validity,
            subject,
            spki,
            extensions,
        })
    }

    /// Check only the signature on the encoded TBSCertificate. The caller
    /// is responsible for authenticating the issuer and its authority.
    pub fn check_signature(&self, issuer: &Certificate<'_>) -> Result<(), Error> {
        self.check_signed_by(issuer.key()?)
    }

    fn key(&self) -> Result<PublicKey<'a>, Error> {
        Ok(PublicKey(Reader(self.spki).only(48)?))
    }

    fn check_signed_by(&self, issuer: PublicKey<'_>) -> Result<(), Error> {
        if let Some(id) = mldsa::scheme(self.signature_algorithm) {
            return issuer.mldsa(id, self.signed, self.signature);
        }
        let scheme = match self.signature_algorithm {
            ed25519::ALGORITHM => return issuer.ed25519(self.signed, self.signature),
            [6, 8, 42, 134, 72, 206, 61, 4, 3, 2] => 0x0403,
            [6, 8, 42, 134, 72, 206, 61, 4, 3, 3] => 0x0503,
            [6, 8, 42, 134, 72, 206, 61, 4, 3, 4] => 0x0603,
            _ => {
                return issuer.rsa(
                    rsa::certificate_scheme(self.signature_algorithm)?,
                    self.signed,
                    self.signature,
                );
            }
        };
        issuer.ecdsa(scheme, self.signed, self.signature, false)
    }

    /// Verify the TLS 1.3 server CertificateVerify body, excluding the
    /// handshake header. RSA PKCS#1 v1.5 is excluded from this context.
    pub fn server_verify(&self, transcript_hash: &[u8], body: &[u8]) -> Result<(), Error> {
        let (scheme, signature) = proof_parts(body).ok_or(Error::Signature)?;
        self.verify_proof(transcript_hash, scheme, signature)
    }

    pub(crate) fn public_key_algorithm(&self) -> Result<&'a [u8], Error> {
        Reader(self.key()?.0).take(48)
    }

    pub(crate) fn verify_proof(
        &self,
        transcript_hash: &[u8],
        scheme: u16,
        signature: &[u8],
    ) -> Result<(), Error> {
        if !matches!(transcript_hash.len(), 32 | 48) {
            return Err(Error::Signature);
        }
        const CONTEXT: &[u8] = b"TLS 1.3, server CertificateVerify\0";
        let mut signed = [32u8; 64 + CONTEXT.len() + 48];
        let offset = 64 + CONTEXT.len();
        signed[64..offset].copy_from_slice(CONTEXT);
        let end = offset + transcript_hash.len();
        signed[offset..end].copy_from_slice(transcript_hash);
        match scheme {
            0x0904..=0x0906 => self.mldsa(scheme, &signed[..end], signature),
            0x0807 => self.ed25519(&signed[..end], signature),
            0x0804..=0x0806 => self.rsa(scheme, &signed[..end], signature),
            0x0403 | 0x0503 | 0x0603 => self.ecdsa(scheme, &signed[..end], signature, true),
            _ => Err(Error::Unsupported),
        }
    }

    /// TLS 1.3 binds each ECDSA scheme to one curve. TLS 1.2 and X.509
    /// can use any of the three digests with any supported curve.
    pub fn ecdsa(
        &self,
        scheme: u16,
        message: &[u8],
        signature: &[u8],
        tls13: bool,
    ) -> Result<(), Error> {
        self.key()?.ecdsa(scheme, message, signature, tls13)
    }
}

// Trust anchors store the contents of the SPKI sequence, whereas the
// certificate API exposes the complete DER. Verify both without re-encoding.
#[derive(Clone, Copy)]
struct PublicKey<'a>(&'a [u8]);

// An invalid ECDSA integer pair is a failed signature. Keep malformed
// certificate or public-key DER distinct so the peer gets the right alert.
fn ecdsa_pair(signature: &[u8]) -> Result<(&[u8], &[u8]), Error> {
    let mut sig = Reader(Reader(signature).only(0x30)?);
    let r = sig.positive()?;
    let s = sig.positive()?;
    sig.end()?;
    Ok((r, s))
}

impl PublicKey<'_> {
    fn ecdsa(
        self,
        scheme: u16,
        message: &[u8],
        signature: &[u8],
        tls13: bool,
    ) -> Result<(), Error> {
        let mut key = Reader(self.0);
        let mut algorithm = Reader(key.take(0x30)?);
        if algorithm.take(6)? != [42, 134, 72, 206, 61, 2, 1] {
            return Err(Error::Unsupported);
        }
        let curve = match algorithm.only(6)? {
            [42, 134, 72, 206, 61, 3, 1, 7] => 0x0403,
            [43, 129, 4, 0, 34] => 0x0503,
            [43, 129, 4, 0, 35] => 0x0603,
            _ => return Err(Error::Unsupported),
        };
        if tls13 && curve != scheme {
            return Err(Error::Unsupported);
        }
        let public = key.bits()?;
        key.end()?;
        let (r, s) = ecdsa_pair(signature).map_err(|_| Error::Signature)?;
        let verify = match curve {
            0x0403 => p256::verify_ecdsa,
            0x0503 => p384::verify_ecdsa,
            _ => p521::verify_ecdsa,
        };
        let valid = match scheme {
            0x0403 => verify(public, &Sha256::digest(message), r, s),
            0x0503 => verify(public, &Sha384::digest(message), r, s),
            0x0603 => verify(public, &sha512(message), r, s),
            _ => return Err(Error::Unsupported),
        };
        if valid { Ok(()) } else { Err(Error::Signature) }
    }
}
