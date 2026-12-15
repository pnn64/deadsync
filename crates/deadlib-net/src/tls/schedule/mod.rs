//! Client-side TLS 1.3 key schedule (RFC 8446 sections 4.4, 7.1 and 7.2).
//! The caller parses handshake messages and authenticates the certificate
//! and CertificateVerify independently. A valid Finished alone cannot do that.
use super::kdf::{Digest, Hkdf, Hmac, wipe};
use deadlib_hash::{Sha256, Sha384};

#[cfg(test)]
mod tests;

// Public, input-independent results for the two TLS 1.3 hashes.
// Tests recompute these with the ordinary key derivation path.
pub trait ScheduleHash: Digest {
    const ZERO: Self::Output;
    const EMPTY_HASH: Self::Output;
    const NO_PSK_SALT: Self::Output;
}
impl ScheduleHash for Sha256 {
    const ZERO: Self::Output = [0; 32];
    const EMPTY_HASH: Self::Output = [
        0xe3, 0xb0, 0xc4, 0x42, 0x98, 0xfc, 0x1c, 0x14, 0x9a, 0xfb, 0xf4, 0xc8, 0x99, 0x6f, 0xb9,
        0x24, 0x27, 0xae, 0x41, 0xe4, 0x64, 0x9b, 0x93, 0x4c, 0xa4, 0x95, 0x99, 0x1b, 0x78, 0x52,
        0xb8, 0x55,
    ];
    const NO_PSK_SALT: Self::Output = [
        0x6f, 0x26, 0x15, 0xa1, 0x08, 0xc7, 0x02, 0xc5, 0x67, 0x8f, 0x54, 0xfc, 0x9d, 0xba, 0xb6,
        0x97, 0x16, 0xc0, 0x76, 0x18, 0x9c, 0x48, 0x25, 0x0c, 0xeb, 0xea, 0xc3, 0x57, 0x6c, 0x36,
        0x11, 0xba,
    ];
}
impl ScheduleHash for Sha384 {
    const ZERO: Self::Output = [0; 48];
    const EMPTY_HASH: Self::Output = [
        0x38, 0xb0, 0x60, 0xa7, 0x51, 0xac, 0x96, 0x38, 0x4c, 0xd9, 0x32, 0x7e, 0xb1, 0xb1, 0xe3,
        0x6a, 0x21, 0xfd, 0xb7, 0x11, 0x14, 0xbe, 0x07, 0x43, 0x4c, 0x0c, 0xc7, 0xbf, 0x63, 0xf6,
        0xe1, 0xda, 0x27, 0x4e, 0xde, 0xbf, 0xe7, 0x6f, 0x65, 0xfb, 0xd5, 0x1a, 0xd2, 0xf1, 0x48,
        0x98, 0xb9, 0x5b,
    ];
    const NO_PSK_SALT: Self::Output = [
        0x15, 0x91, 0xda, 0xc5, 0xcb, 0xbf, 0x03, 0x30, 0xa4, 0xa8, 0x4d, 0xe9, 0xc7, 0x53, 0x33,
        0x0e, 0x92, 0xd0, 0x1f, 0x0a, 0x88, 0x21, 0x4b, 0x44, 0x64, 0x97, 0x2f, 0xd6, 0x68, 0x04,
        0x9e, 0x93, 0xe5, 0x2f, 0x2b, 0x16, 0xfa, 0xd9, 0x22, 0xfd, 0xc0, 0x58, 0x44, 0x78, 0x42,
        0x8f, 0x28, 0x2b,
    ];
}

#[derive(Default)]
pub struct Transcript<H: ScheduleHash>(H);

impl<H: ScheduleHash> Transcript<H> {
    /// Feed handshake bytes including their four-byte headers. Record headers
    /// and compatibility ChangeCipherSpec records never enter the transcript.
    pub fn push(&mut self, encoded: &[u8]) {
        self.0.absorb(encoded);
    }

    pub fn hash(&self) -> H::Output {
        self.0.clone().finish()
    }

    /// The retry replaces the first ClientHello with a synthetic message_hash.
    pub fn after_retry(first_hello: &[u8], retry: &[u8]) -> Self {
        let mut first = H::default();
        first.absorb(first_hello);
        let mut transcript = Self::default();
        transcript.push(&[254, 0, 0, H::LEN as u8]);
        transcript.push(first.finish().as_ref());
        transcript.push(retry);
        transcript
    }

    /// Start immediately after ServerHello. Only pass an accepted PSK.
    pub fn handshake(self, shared: &[u8], psk: Option<&Secret<H>>) -> Handshake<H> {
        let salt = match psk {
            Some(psk) => derive(
                &Hkdf::<H>::extract(None, psk.bytes()),
                b"derived",
                H::EMPTY_HASH.as_ref(),
            ),
            None => Secret(H::NO_PSK_SALT),
        };
        let keys = Hkdf::<H>::extract(Some(salt.bytes()), shared);
        let hash = self.hash();
        Handshake {
            client: derive(&keys, b"c hs traffic", hash.as_ref()),
            server: derive(&keys, b"s hs traffic", hash.as_ref()),
            master_salt: derive(&keys, b"derived", H::EMPTY_HASH.as_ref()),
            transcript: self,
        }
    }
}

pub struct Secret<H: ScheduleHash>(H::Output);

impl<H: ScheduleHash> Drop for Secret<H> {
    fn drop(&mut self) {
        wipe(self.0.as_mut());
    }
}

fn derive<H: ScheduleHash>(keys: &Hkdf<H>, label: &[u8], context: &[u8]) -> Secret<H> {
    let mut secret = Secret::<H>(H::ZERO);
    keys.expand_label(label, context, secret.0.as_mut())
        .expect("fixed TLS label and bounded context");
    secret
}

pub struct RecordKeys<const N: usize> {
    pub key: [u8; N],
    pub iv: [u8; 12],
}
impl<const N: usize> Drop for RecordKeys<N> {
    fn drop(&mut self) {
        wipe(&mut self.key);
        wipe(&mut self.iv);
    }
}

impl<H: ScheduleHash> Secret<H> {
    pub fn bytes(&self) -> &[u8] {
        self.0.as_ref()
    }

    pub fn record_keys<const N: usize>(&self) -> RecordKeys<N> {
        const {
            assert!(N == 16 || N == 32);
        }
        let keys = Hkdf::<H>::from_secret(&self.0);
        let mut out = RecordKeys {
            key: [0; N],
            iv: [0; 12],
        };
        keys.expand_label(b"key", &[], &mut out.key).unwrap();
        keys.expand_label(b"iv", &[], &mut out.iv).unwrap();
        out
    }

    /// Advance only the changing direction. Its new record counter starts at zero.
    pub fn update(self) -> Self {
        self.next_secret()
    }
    pub(super) fn next_secret(&self) -> Self {
        derive(&Hkdf::<H>::from_secret(&self.0), b"traffic upd", &[])
    }

    fn finished(&self, hash: &H::Output) -> H::Output {
        let key = derive(&Hkdf::<H>::from_secret(&self.0), b"finished", &[]);
        Hmac::<H>::new(key.bytes()).sign(&[hash.as_ref()])
    }

    /// The binder transcript ends before the binders vector, with unmodified
    /// enclosing lengths. On retry it starts with the synthetic message_hash.
    pub fn binder(&self, truncated: &Transcript<H>) -> H::Output {
        let early = Hkdf::<H>::extract(None, self.bytes());
        derive(&early, b"res binder", H::EMPTY_HASH.as_ref()).finished(&truncated.hash())
    }
}

pub struct Handshake<H: ScheduleHash> {
    pub client: Secret<H>,
    pub server: Secret<H>,
    master_salt: Secret<H>,
    pub transcript: Transcript<H>,
}
pub struct Application<H: ScheduleHash> {
    pub client: Secret<H>,
    pub server: Secret<H>,
    pub exporter: Secret<H>,
    resumption: Secret<H>,
    pub client_finished: H::Output,
}

#[derive(Debug, PartialEq, Eq)]
pub struct InvalidFinished;

pub(super) fn matches_tag(expected: &[u8], received: &[u8]) -> bool {
    if expected.len() != received.len() {
        return false;
    }
    let mut diff = 0u8;
    for (&a, &b) in expected.iter().zip(received) {
        diff |= a ^ b;
    }
    // Preserve the full reduction rather than expressing slice equality.
    std::hint::black_box(diff) == 0
}

impl<H: ScheduleHash> Handshake<H> {
    #[cfg(test)]
    pub(super) fn test_application(self) -> Application<H> {
        let tag = self.server.finished(&self.transcript.hash());
        self.verify(tag.as_ref(), &[]).unwrap()
    }

    /// Transcript must end just before the server Finished. Consume this
    /// state even on failure. Optional outgoing messages (e.g. an empty
    /// Certificate) affect client Finished and resumption, never app traffic.
    pub fn verify(
        self,
        server_finished: &[u8],
        client_messages: &[u8],
    ) -> Result<Application<H>, InvalidFinished> {
        let mut t = self.transcript;
        let mut expected = self.server.finished(&t.hash());
        let valid = matches_tag(expected.as_ref(), server_finished);
        wipe(expected.as_mut());
        if !valid {
            return Err(InvalidFinished);
        }
        let header = [20, 0, 0, H::LEN as u8];
        t.push(&header);
        t.push(server_finished);
        let hash = t.hash();
        let master = Hkdf::<H>::extract(Some(self.master_salt.bytes()), H::ZERO.as_ref());
        let client = derive(&master, b"c ap traffic", hash.as_ref());
        let server = derive(&master, b"s ap traffic", hash.as_ref());
        let exporter = derive(&master, b"exp master", hash.as_ref());
        let client_finished = if client_messages.is_empty() {
            self.client.finished(&hash)
        } else {
            t.push(client_messages);
            self.client.finished(&t.hash())
        };
        t.push(&header);
        t.push(client_finished.as_ref());
        let resumption = derive(&master, b"res master", t.0.finish().as_ref());
        Ok(Application {
            client,
            server,
            exporter,
            resumption,
            client_finished,
        })
    }
}
impl<H: ScheduleHash> Application<H> {
    /// NewSessionTicket encodes the nonce length in one byte.
    pub fn ticket(&self, nonce: &[u8]) -> Option<Secret<H>> {
        (nonce.len() <= 255).then(|| {
            derive(
                &Hkdf::<H>::from_secret(&self.resumption.0),
                b"resumption",
                nonce,
            )
        })
    }
}
