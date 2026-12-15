//! Experimental one-direction TLS AES-GCM and ChaCha20-Poly1305 traffic keys.
//! RFC 5288 section 3, RFC 7905 section 2 and RFC 8446 sections 5.2 and 5.3.
//! Only the record layer is implemented. Handshake state, key updates
//! and certificate validation remain outside this module.
#[cfg(any(
    target_arch = "x86_64",
    all(target_arch = "x86", target_feature = "sse2")
))]
mod aes;
#[cfg(any(
    target_arch = "x86_64",
    all(target_arch = "x86", target_feature = "sse2")
))]
mod chacha;
mod field;
mod poly;
#[cfg(any(
    test,
    not(any(
        target_arch = "x86_64",
        all(target_arch = "x86", target_feature = "sse2")
    ))
))]
mod portable;
#[path = "software/sbox.rs"]
mod sbox;
pub use aes::Key as Aes;
pub use chacha::Key as ChaCha;
#[cfg(not(any(
    target_arch = "x86_64",
    all(target_arch = "x86", target_feature = "sse2")
)))]
use portable::{aes, chacha};

pub trait Cipher: Sized {
    const EXPLICIT_NONCE: bool;
    const MAX_RECORDS: u64;
    fn new(key: &[u8]) -> Option<Self>;
    fn seal(
        &self,
        nonce: [u8; 16],
        aad: [u8; 16],
        aad_len: usize,
        input: &[u8],
        data: &mut [u8],
    ) -> [u8; 16];
    fn open(
        &self,
        nonce: [u8; 16],
        aad: [u8; 16],
        aad_len: usize,
        data: &mut [u8],
        tag: &[u8; 16],
    ) -> bool;
}

#[cfg(test)]
mod tests;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Version {
    Tls12,
    Tls13,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    TooLong,
    ShortBuffer,
    Invalid,
    BadTag,
    InvalidInner,
    ProtectedCcs,
    KeyExhausted,
}

impl std::fmt::Display for Error {
    fn fmt(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        out.write_str(match self {
            Self::BadTag => "cannot decrypt peer's message",
            Self::TooLong => "peer sent excess record size",
            Self::InvalidInner => "peer misbehaved: IllegalTlsInnerPlaintext",
            Self::ProtectedCcs => "peer misbehaved: IllegalMiddleboxChangeCipherSpec",
            _ => return write!(out, "invalid encrypted TLS record: {self:?}"),
        })
    }
}
impl std::error::Error for Error {}

const LIMIT: usize = 1 << 14;
// Exclusive bound on the wire payload, matching the transport deframer.
// No authenticated application fragment can exceed LIMIT.
pub(super) const MAX_PAYLOAD: usize = LIMIT + 2048;

const APPLICATION: u8 = 23;

struct Traffic<C: Cipher> {
    key: C,
    iv: [u8; 12],
    version: Version,
    seq: u64,
}

pub struct Sender<C: Cipher>(Traffic<C>);
pub struct Receiver<C: Cipher>(Traffic<C>);

/// Keep the encrypted payload aligned despite different wire prefixes.
#[repr(align(16))]
pub struct Buffer([u8; LIMIT + 16 + 1 + 16]);

impl Buffer {
    pub fn new() -> Self {
        Self([0; LIMIT + 33])
    }
    pub fn wire<C: Cipher>(&mut self, version: Version) -> &mut [u8] {
        let prefix = match version {
            Version::Tls12 if C::EXPLICIT_NONCE => 13,
            _ => 5,
        };
        &mut self.0[16 - prefix..]
    }
}

impl<C: Cipher> Traffic<C> {
    fn new(version: Version, key: &[u8], iv: [u8; 12], seq: u64) -> Option<Self> {
        Some(Self {
            key: C::new(key)?,
            iv,
            version,
            seq,
        })
    }

    fn nonce(&self) -> [u8; 16] {
        let mut j0 = [0; 16];
        j0[..12].copy_from_slice(&self.iv);
        let seq = self.seq.to_be_bytes();
        for i in 0..8 {
            j0[i + 4] ^= seq[i];
        }
        j0[15] = 1;
        j0
    }

    fn aad(&self, header: &[u8; 5], size: usize) -> ([u8; 16], usize) {
        let mut bytes = [0; 16];
        match self.version {
            Version::Tls12 => {
                bytes[..8].copy_from_slice(&self.seq.to_be_bytes());
                bytes[8..11].copy_from_slice(&header[..3]);
                bytes[11..13].copy_from_slice(&(size as u16).to_be_bytes());
                (bytes, 13)
            }
            Version::Tls13 => {
                bytes[..5].copy_from_slice(header);
                (bytes, 5)
            }
        }
    }
}

impl<C: Cipher> Sender<C> {
    /// TLS 1.2 AES-GCM uses the four-byte salt and eight-byte explicit nonce
    /// offset from the key block. ChaCha20 and TLS 1.3 use the traffic IV directly.
    pub fn new(version: Version, key: &[u8], iv: [u8; 12], seq: u64) -> Option<Self> {
        Traffic::new(version, key, iv, seq).map(Self)
    }

    pub fn seal<'a>(
        &mut self,
        kind: u8,
        input: &[u8],
        out: &'a mut [u8],
    ) -> Result<&'a mut [u8], Error> {
        let t = &mut self.0;
        if t.seq >= C::MAX_RECORDS {
            return Err(Error::KeyExhausted);
        }
        if input.len() > LIMIT {
            return Err(Error::TooLong);
        }
        let v13 = t.version == Version::Tls13;
        if !matches!(kind, 21..=23) {
            return Err(Error::Invalid);
        }
        let len = input.len()
            + if v13 {
                17
            } else if C::EXPLICIT_NONCE {
                24
            } else {
                16
            };
        let wire = out.get_mut(..5 + len).ok_or(Error::ShortBuffer)?;
        let header = [
            if v13 { APPLICATION } else { kind },
            3,
            3,
            (len >> 8) as u8,
            len as u8,
        ];
        wire[..5].copy_from_slice(&header);
        let nonce = t.nonce();
        let (aad, n) = t.aad(&header, input.len());
        let start = if v13 {
            wire[5 + input.len()] = kind;
            5
        } else if !C::EXPLICIT_NONCE {
            5
        } else {
            wire[5..13].copy_from_slice(&nonce[4..12]);
            13
        };
        let (body, tag) = wire[start..].split_at_mut(5 + len - start - 16);
        t.seq += 1;
        tag.copy_from_slice(&t.key.seal(nonce, aad, n, input, body));
        Ok(wire)
    }
}

impl<C: Cipher> Receiver<C> {
    pub fn new(version: Version, key: &[u8], iv: [u8; 12], seq: u64) -> Option<Self> {
        Traffic::new(version, key, iv, seq).map(Self)
    }

    /// Consume exactly one record. A failed open permanently invalidates
    /// this direction so a caller cannot retry against the same sequence.
    pub fn open<'a>(&mut self, wire: &'a mut [u8]) -> Result<(u8, &'a [u8]), Error> {
        let t = &mut self.0;
        if t.seq >= C::MAX_RECORDS {
            return Err(Error::KeyExhausted);
        }
        let result = t.decrypt(wire);
        t.seq = if result.is_ok() {
            t.seq + 1
        } else {
            C::MAX_RECORDS
        };
        result
    }
}

impl<C: Cipher> Traffic<C> {
    fn decrypt<'a>(&self, wire: &'a mut [u8]) -> Result<(u8, &'a [u8]), Error> {
        let (header, payload) = wire.split_first_chunk_mut::<5>().ok_or(Error::Invalid)?;
        let len = u16::from_be_bytes([header[3], header[4]]) as usize;
        if header[1..3] != [3, 3] || len != payload.len() {
            return Err(Error::Invalid);
        }
        let v13 = self.version == Version::Tls13;
        let mut nonce = self.nonce();
        let protected = if v13 {
            if header[0] != APPLICATION {
                return Err(Error::Invalid);
            }
            payload
        } else if !C::EXPLICIT_NONCE {
            payload
        } else {
            let (explicit, data) = payload.split_first_chunk_mut::<8>().ok_or(Error::BadTag)?;
            nonce[4..12].copy_from_slice(explicit);
            data
        };
        let (body, tag) = protected
            .split_last_chunk_mut::<16>()
            .ok_or(Error::BadTag)?;
        if len >= MAX_PAYLOAD {
            return Err(Error::TooLong);
        }
        let (aad, n) = self.aad(header, body.len());
        if !self.key.open(nonce, aad, n, body, tag) {
            return Err(Error::BadTag);
        }
        // Authenticate before classifying a bounded, oversized message.
        // Never expose decrypted bytes when the tag or size is invalid.
        if body.len() > LIMIT + usize::from(v13) {
            return Err(Error::TooLong);
        }
        if !v13 {
            return Ok((header[0], body));
        }
        let index = body
            .iter()
            .rposition(|&b| b != 0)
            .ok_or(Error::InvalidInner)?;
        if body[index] == 20 {
            return Err(Error::ProtectedCcs);
        }
        Ok((body[index], &body[..index]))
    }
}
