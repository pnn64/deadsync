//! Test fixture only. Rustls authenticates the temporary peer and finishes
//! negotiation. Consume the client before switching to test traffic keys,
//! so the original connection cannot also send under the same nonce.
use crate::{
    peer::*,
    record::{Aes, Buffer, ChaCha, Cipher, Receiver, Sender, Version},
};
use rustls::{
    CipherSuite, ClientConfig, ClientConnection, ConnectionTrafficSecrets, RootCertStore,
    ServerConnection,
    crypto::cipher::{AeadKey, Iv},
    version,
};
use std::io::{Read, Write};
use std::sync::Arc;

pub trait Suite: Cipher {
    const NAME: &'static str;
    const LEN: usize;
}
impl Suite for Aes<16> {
    const NAME: &'static str = "aes128";
    const LEN: usize = 16;
}
impl Suite for Aes<32> {
    const NAME: &'static str = "aes256";
    const LEN: usize = 32;
}
impl Suite for ChaCha {
    const NAME: &'static str = "chacha20";
    const LEN: usize = 32;
}

fn config<C: Suite>() -> Arc<ClientConfig> {
    let mut store = RootCertStore::empty();
    store.add(std::fs::read("ca.der").unwrap().into()).unwrap();
    let mut provider = rustls::crypto::aws_lc_rs::default_provider();
    provider.cipher_suites.retain(|suite| match suite.suite() {
        CipherSuite::TLS13_AES_128_GCM_SHA256
        | CipherSuite::TLS_ECDHE_ECDSA_WITH_AES_128_GCM_SHA256
        | CipherSuite::TLS_ECDHE_RSA_WITH_AES_128_GCM_SHA256 => C::LEN == 16,
        CipherSuite::TLS13_AES_256_GCM_SHA384
        | CipherSuite::TLS_ECDHE_ECDSA_WITH_AES_256_GCM_SHA384
        | CipherSuite::TLS_ECDHE_RSA_WITH_AES_256_GCM_SHA384 => C::EXPLICIT_NONCE && C::LEN == 32,
        CipherSuite::TLS13_CHACHA20_POLY1305_SHA256
        | CipherSuite::TLS_ECDHE_ECDSA_WITH_CHACHA20_POLY1305_SHA256
        | CipherSuite::TLS_ECDHE_RSA_WITH_CHACHA20_POLY1305_SHA256 => !C::EXPLICIT_NONCE,
        _ => false,
    });
    let mut config = ClientConfig::builder_with_provider(Arc::new(provider))
        .with_safe_default_protocol_versions()
        .unwrap()
        .with_root_certificates(store)
        .with_no_client_auth();
    config.enable_secret_extraction = true;
    config.resumption = rustls::client::Resumption::disabled();
    Arc::new(config)
}

fn traffic<C: Suite>(secret: ConnectionTrafficSecrets) -> (AeadKey, Iv) {
    match secret {
        ConnectionTrafficSecrets::Aes128Gcm { key, iv } if C::LEN == 16 => (key, iv),
        ConnectionTrafficSecrets::Aes256Gcm { key, iv } if C::EXPLICIT_NONCE && C::LEN == 32 => {
            (key, iv)
        }
        ConnectionTrafficSecrets::Chacha20Poly1305 { key, iv } if !C::EXPLICIT_NONCE => (key, iv),
        _ => panic!("unexpected cipher"),
    }
}

// Rustls exposes a constructor for 32-byte AeadKeys only. A disposable
// handshake gives the test both endpoints' matching 16-byte keys without
// relying on a private layout. Neither endpoint sends application data.
pub fn short_keys() -> (AeadKey, AeadKey) {
    let mut config = server(&version::TLS13);
    let server_config = Arc::get_mut(&mut config).unwrap();
    server_config.send_tls13_tickets = 0;
    server_config.enable_secret_extraction = true;
    let mut peer = ServerConnection::new(config).unwrap();
    let mut client =
        ClientConnection::new(self::config::<Aes<16>>(), "localhost".try_into().unwrap()).unwrap();
    super::memory::handshake(&mut client, &mut peer);
    let tx = traffic::<Aes<16>>(client.dangerous_extract_secrets().unwrap().tx.1).0;
    let rx = traffic::<Aes<16>>(peer.dangerous_extract_secrets().unwrap().rx.1).0;
    assert!(tx.as_ref() == rx.as_ref());
    (tx, rx)
}

pub fn check<C: Suite>() {
    let config = config::<C>();
    for (v, version) in [
        (Version::Tls12, &version::TLS12),
        (Version::Tls13, &version::TLS13),
    ] {
        let mut peer = server(version);
        // No post-handshake ticket messages in the application data test.
        Arc::get_mut(&mut peer).unwrap().send_tls13_tickets = 0;
        let (listener, addr) = listen();
        let body: [u8; 32769] = core::array::from_fn(|i| (i ^ (i >> 8)) as u8);
        std::thread::scope(|scope| {
            scope.spawn(|| {
                let mut stream = tls(socket(listener.accept().unwrap().0), &peer);
                let mut bytes = [0; 32769];
                stream.read_exact(&mut bytes).unwrap();
                assert_eq!(bytes, body);
                for part in bytes.chunks(953) {
                    stream.write_all(part).unwrap();
                    stream.flush().unwrap();
                }
                stream.conn.send_close_notify();
                stream.flush().unwrap();
                assert_eq!(stream.read(&mut [0]).unwrap(), 0);
            });
            let mut socket = dial(addr);
            let mut client =
                ClientConnection::new(config.clone(), "localhost".try_into().unwrap()).unwrap();
            while client.is_handshaking() || client.wants_write() {
                client.complete_io(&mut socket).unwrap();
            }
            assert_eq!(client.protocol_version(), Some(version.version));
            let keys = client.dangerous_extract_secrets().unwrap();
            let (key, iv) = traffic::<C>(keys.tx.1);
            let mut tx =
                Sender::<C>::new(v, key.as_ref(), iv.as_ref().try_into().unwrap(), keys.tx.0)
                    .unwrap();
            let (key, iv) = traffic::<C>(keys.rx.1);
            let mut rx =
                Receiver::<C>::new(v, key.as_ref(), iv.as_ref().try_into().unwrap(), keys.rx.0)
                    .unwrap();
            let mut buf = Buffer::new();
            for chunk in body.chunks(16384) {
                socket
                    .write_all(tx.seal(23, chunk, buf.wire::<C>(v)).unwrap())
                    .unwrap();
            }
            let mut pending = &body[..];
            loop {
                let wire = buf.wire::<C>(v);
                socket.read_exact(&mut wire[..5]).unwrap();
                let end = 5 + u16::from_be_bytes([wire[3], wire[4]]) as usize;
                socket.read_exact(&mut wire[5..end]).unwrap();
                let (kind, bytes) = rx.open(&mut wire[..end]).unwrap();
                if kind == 21 {
                    assert_eq!(bytes, [1, 0]);
                    assert!(pending.is_empty());
                    break;
                }
                assert_eq!(kind, 23);
                pending = pending.strip_prefix(bytes).unwrap();
            }
            socket
                .write_all(tx.seal(21, &[1, 0], buf.wire::<C>(v)).unwrap())
                .unwrap();
        });
        eprintln!(
            "{v:?}: {} loopback record exchange and close_notify passed",
            C::NAME
        );
    }
}
