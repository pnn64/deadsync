//! Standalone record checks for cross targets without a Rustls toolchain.
//! Compile with rustc --edition 2024 -O. Compare the output file byte for
//! byte against a host that also passes the Rustls differential suite.
#[path = "../serial-reference/allocations.rs"]
#[allow(dead_code)]
mod counter;
#[path = "../../crates/deadlib-net/src/tls/record/mod.rs"]
mod record;
use record::{Aes, Buffer, ChaCha, Cipher, Receiver, Sender, Version};
use std::hint::black_box;
use std::io::{BufWriter, Write};

fn exercise<C: Cipher>(v: Version, name: &str, key: &[u8], out: &mut impl Write) {
    let iv = [0x4a; 12];
    let mut tx = Sender::<C>::new(v, key, iv, 0).unwrap();
    let mut rx = Receiver::<C>::new(v, key, iv, 0).unwrap();
    let input: [u8; 16384] = core::array::from_fn(|i| (i ^ (i >> 6)) as u8);
    let mut buf = Buffer::new();
    for n in (0..=512).chain([703, 704, 705, 4095, 4096, 4097, 16382, 16383, 16384]) {
        let kind = 21 + (n % 3) as u8;
        let wire = tx.seal(kind, &input[..n], buf.wire::<C>(v)).unwrap();
        out.write_all(wire).unwrap();
        assert_eq!(rx.open(wire), Ok((kind, &input[..n])));
    }
    for n in [64, 16384] {
        let label = format!("{v:?}_{name}_{n}");
        counter::measure(&label, "native", 64, &mut || {
            let wire = tx
                .seal(23, black_box(&input[..n]), buf.wire::<C>(v))
                .unwrap();
            black_box(rx.open(black_box(wire)).unwrap());
        });
    }
}
fn main() {
    let path = std::env::args_os()
        .nth(1)
        .expect("supply a new output file");
    let mut out = BufWriter::new(std::fs::File::create_new(path).unwrap());
    // Public, deterministic test keys, never used for a real connection.
    for v in [Version::Tls12, Version::Tls13] {
        let key = core::array::from_fn::<_, 32, _>(|i| (i * 37) as u8);
        exercise::<Aes<16>>(v, "aes128", &key[..16], &mut out);
        exercise::<Aes<32>>(v, "aes256", &key, &mut out);
        exercise::<ChaCha>(v, "chacha20", &[0x5c; 32], &mut out);
    }
    out.flush().unwrap();
}
