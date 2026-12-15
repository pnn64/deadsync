//! Compare P-521 certificate and handshake signatures with Rustls.
#![allow(clippy::duplicate_mod)]
mod signatures;
fn main() {
    eprintln!("reference=rustls candidate=p521-only");
    signatures::compare::<0x0603>();
}
