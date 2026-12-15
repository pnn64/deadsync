//! In-memory TLS handshake with a disposable server and client.
use rustls::{ClientConnection, ServerConnection};

pub(super) fn handshake(client: &mut ClientConnection, peer: &mut ServerConnection) {
    let mut wire = Vec::new();
    while peer.is_handshaking() || client.is_handshaking() {
        assert!(client.wants_write() || peer.wants_write());
        while client.wants_write() {
            client.write_tls(&mut wire).unwrap();
        }
        let mut data = &wire[..];
        while !data.is_empty() {
            assert_ne!(peer.read_tls(&mut data).unwrap(), 0);
            peer.process_new_packets().unwrap();
        }
        wire.clear();
        while peer.wants_write() {
            peer.write_tls(&mut wire).unwrap();
        }
        let mut data = &wire[..];
        while !data.is_empty() {
            assert_ne!(client.read_tls(&mut data).unwrap(), 0);
            client.process_new_packets().unwrap();
        }
        wire.clear();
    }
}
