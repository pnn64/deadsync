//! Local Rustls test peer. Change one complete handshake message in a
//! disposable fixture, before encryption where required.
use super::*;
use rustls::{
    CipherSuiteCommon, ConnectionTrafficSecrets, ContentType, SupportedCipherSuite,
    Tls12CipherSuite, Tls13CipherSuite,
    crypto::{
        aws_lc_rs::{cipher_suite::*, default_provider},
        cipher::*,
    },
};

enum Part {
    Signature,
    Body,
    Message,
}

struct Edit {
    kind: u8,
    body: Vec<u8>,
    part: Part,
}

thread_local! {
    static POST: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    static BODY: std::cell::RefCell<Option<Edit>> = const {std::cell::RefCell::new(None)};
}

pub(super) fn with_body<T>(kind: u8, body: &[u8], run: impl FnOnce() -> T) -> T {
    with_edit(
        kind,
        body,
        if kind == 12 {
            Part::Signature
        } else {
            Part::Body
        },
        run,
    )
}

pub(super) fn with_exchange<T>(body: &[u8], run: impl FnOnce() -> T) -> T {
    with_edit(12, body, Part::Body, run)
}

pub(super) fn with_message<T>(kind: u8, message: &[u8], run: impl FnOnce() -> T) -> T {
    with_edit(kind, message, Part::Message, run)
}

fn with_edit<T>(kind: u8, body: &[u8], part: Part, run: impl FnOnce() -> T) -> T {
    assert!(
        BODY.replace(Some(Edit {
            kind,
            body: body.to_vec(),
            part
        }))
        .is_none()
    );
    let result = run();
    BODY.take();
    result
}

fn replace(messages: &mut Vec<u8>) -> bool {
    BODY.with_borrow(|replacement| {
        let Some(Edit { kind, body, part }) = replacement else {
            return false;
        };
        let mut at = 0;
        while at < messages.len() {
            let head = &messages[at..at + 4];
            let end = at + 4 + u32::from_be_bytes([0, head[1], head[2], head[3]]) as usize;
            if head[0] == *kind {
                let start = match part {
                    Part::Message => {
                        messages.splice(at..end, body.iter().copied());
                        return true;
                    }
                    // Keep the peer's ECDHE parameters.
                    Part::Signature => at + 8 + usize::from(messages[at + 7]),
                    Part::Body => at + 4,
                };
                let n = start + body.len() - at - 4;
                messages[at + 1..at + 4].copy_from_slice(&(n as u32).to_be_bytes()[1..]);
                messages.splice(start..end, body.iter().copied());
                return true;
            }
            at = end;
        }
        false
    })
}

pub(super) fn legacy(records: &mut Vec<u8>) {
    if !BODY.with_borrow(|v| {
        matches!(
            v,
            Some(Edit {
                kind: 4 | 11..=14 | 22,
                ..
            })
        )
    }) {
        return;
    }
    let mut at = 0;
    while at < records.len() {
        let end = at + 5 + usize::from(u16::from_be_bytes([records[at + 3], records[at + 4]]));
        if records[at] == 20 {
            return;
        }
        if records[at] == 22 {
            let mut payload = records[at + 5..end].to_vec();
            if replace(&mut payload) {
                records[at + 3..at + 5].copy_from_slice(&(payload.len() as u16).to_be_bytes());
                records.splice(at + 5..end, payload);
                return;
            }
        }
        at = end;
    }
}

struct Fixture<T: 'static>(&'static T);
struct Writer(Box<dyn MessageEncrypter>);
impl Tls12AeadAlgorithm for Fixture<Tls12CipherSuite> {
    fn encrypter(&self, key: AeadKey, iv: &[u8], extra: &[u8]) -> Box<dyn MessageEncrypter> {
        Box::new(Writer(self.0.aead_alg.encrypter(key, iv, extra)))
    }
    fn decrypter(&self, key: AeadKey, iv: &[u8]) -> Box<dyn MessageDecrypter> {
        self.0.aead_alg.decrypter(key, iv)
    }
    fn key_block_shape(&self) -> KeyBlockShape {
        self.0.aead_alg.key_block_shape()
    }
    fn extract_keys(
        &self,
        key: AeadKey,
        iv: &[u8],
        explicit: &[u8],
    ) -> Result<ConnectionTrafficSecrets, UnsupportedOperationError> {
        self.0.aead_alg.extract_keys(key, iv, explicit)
    }
}
impl Tls13AeadAlgorithm for Fixture<Tls13CipherSuite> {
    fn encrypter(&self, key: AeadKey, iv: Iv) -> Box<dyn MessageEncrypter> {
        Box::new(Writer(self.0.aead_alg.encrypter(key, iv)))
    }
    fn decrypter(&self, key: AeadKey, iv: Iv) -> Box<dyn MessageDecrypter> {
        self.0.aead_alg.decrypter(key, iv)
    }
    fn key_len(&self) -> usize {
        self.0.aead_alg.key_len()
    }
    fn extract_keys(
        &self,
        key: AeadKey,
        iv: Iv,
    ) -> Result<ConnectionTrafficSecrets, UnsupportedOperationError> {
        self.0.aead_alg.extract_keys(key, iv)
    }
}
// Use the test server's application keys and record sequence. Keep
// its reader intact so it can authenticate the client's reply.
pub(super) fn post(conn: &mut rustls::ServerConnection, records: &[&[u8]]) -> std::io::Result<()> {
    assert!(!POST.replace(true));
    let result = records
        .iter()
        .try_for_each(|data| conn.writer().write_all(data));
    POST.set(false);
    result
}

impl MessageEncrypter for Writer {
    fn encrypt(
        &mut self,
        msg: OutboundPlainMessage<'_>,
        seq: u64,
    ) -> Result<OutboundOpaqueMessage, rustls::Error> {
        if msg.typ == ContentType::ApplicationData && POST.get() {
            return self.0.encrypt(
                OutboundPlainMessage {
                    typ: ContentType::Handshake,
                    ..msg
                },
                seq,
            );
        }
        if msg.typ == ContentType::Handshake {
            let mut payload = msg.payload.to_vec();
            if replace(&mut payload) {
                return self.0.encrypt(
                    OutboundPlainMessage {
                        typ: msg.typ,
                        version: msg.version,
                        payload: payload.as_slice().into(),
                    },
                    seq,
                );
            }
        }
        self.0.encrypt(msg, seq)
    }
    fn encrypted_payload_len(&self, len: usize) -> usize {
        self.0.encrypted_payload_len(len)
    }
}
fn common(base: &CipherSuiteCommon) -> CipherSuiteCommon {
    CipherSuiteCommon {
        suite: base.suite,
        hash_provider: base.hash_provider,
        confidentiality_limit: base.confidentiality_limit,
    }
}

// Only replace the server's outbound message writer. Keep the original
// suite for key derivation, encryption and decoding the client's alert.
#[derive(Clone, Copy, Debug)]
pub(super) enum Cipher {
    Aes128,
    Aes256,
    ChaCha,
}

pub(super) fn encrypted_peer() -> Arc<ServerConfig> {
    protected_peer(false, Cipher::ChaCha)
}

pub(super) fn protected_peer(tls12: bool, cipher: Cipher) -> Arc<ServerConfig> {
    let version = if tls12 {
        &version::TLS12
    } else {
        &version::TLS13
    };
    server_with_provider(version, protected_provider(tls12, cipher))
}

pub(super) fn protected_provider(tls12: bool, cipher: Cipher) -> rustls::crypto::CryptoProvider {
    use SupportedCipherSuite::{Tls12, Tls13};
    use std::sync::LazyLock;
    static LEGACY: [Fixture<Tls12CipherSuite>; 6] = {
        const fn wrap(suite: SupportedCipherSuite) -> Fixture<Tls12CipherSuite> {
            let Tls12(s) = suite else { panic!() };
            Fixture(s)
        }
        [
            wrap(TLS_ECDHE_ECDSA_WITH_AES_128_GCM_SHA256),
            wrap(TLS_ECDHE_RSA_WITH_AES_128_GCM_SHA256),
            wrap(TLS_ECDHE_ECDSA_WITH_AES_256_GCM_SHA384),
            wrap(TLS_ECDHE_RSA_WITH_AES_256_GCM_SHA384),
            wrap(TLS_ECDHE_ECDSA_WITH_CHACHA20_POLY1305_SHA256),
            wrap(TLS_ECDHE_RSA_WITH_CHACHA20_POLY1305_SHA256),
        ]
    };
    static MODERN: [Fixture<Tls13CipherSuite>; 3] = [
        Fixture(TLS13_AES_128_GCM_SHA256.tls13().unwrap()),
        Fixture(TLS13_AES_256_GCM_SHA384.tls13().unwrap()),
        Fixture(TLS13_CHACHA20_POLY1305_SHA256.tls13().unwrap()),
    ];
    static TLS12: LazyLock<[Tls12CipherSuite; 6]> = LazyLock::new(|| {
        std::array::from_fn(|i| {
            let suite = LEGACY[i].0;
            Tls12CipherSuite {
                common: common(&suite.common),
                prf_provider: suite.prf_provider,
                kx: suite.kx,
                sign: suite.sign,
                aead_alg: &LEGACY[i],
            }
        })
    });
    static TLS13: LazyLock<[Tls13CipherSuite; 3]> = LazyLock::new(|| {
        std::array::from_fn(|i| {
            let suite = MODERN[i].0;
            Tls13CipherSuite {
                common: common(&suite.common),
                hkdf_provider: suite.hkdf_provider,
                aead_alg: &MODERN[i],
                quic: None,
            }
        })
    });
    let mut provider = default_provider();
    let i = cipher as usize;
    if tls12 {
        provider.cipher_suites = vec![Tls12(&TLS12[2 * i]), Tls12(&TLS12[2 * i + 1])];
    } else {
        provider.cipher_suites = vec![Tls13(&TLS13[i])];
    }
    provider
}
