//! Compare ML-DSA certificate and handshake signatures with Rustls.
#![allow(clippy::duplicate_mod)]
mod signatures;
fn main() {
    eprintln!("reference=rustls candidate=mldsa-only");
    signatures::compare::<0x0904>();
    signatures::compare::<0x0905>();
    signatures::compare::<0x0906>();
}
