//! Compare Ed25519 certificate and handshake signatures with Rustls.
#![allow(clippy::duplicate_mod)]
mod signatures;
fn main() {
    eprintln!("reference=rustls candidate=ed25519-only");
    signatures::compare::<0x0807>();
}
