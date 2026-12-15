//! Offline differential checks. The independent module has no imports from
//! the reference. Never use these fixed, public test keys for a connection.
mod memory;
mod peer;
#[cfg(any(target_arch = "x86_64", target_arch = "x86"))]
#[macro_use]
#[path = "record_cpu.rs"]
mod cpu;
#[path = "../../crates/deadlib-net/src/tls/record/mod.rs"]
mod record;
mod record_peer;

fn main() {
    if std::env::var_os("REQUIRE_TLS_CANDIDATE").is_some() {
        eprintln!("Record-only comparison. No independent handshake.");
        std::process::exit(2);
    }
    #[cfg(any(target_arch = "x86_64", target_arch = "x86"))]
    let profile = cpu::PROFILE.name;
    #[cfg(not(any(target_arch = "x86_64", target_arch = "x86")))]
    let profile = "host";
    eprintln!("reference=rustls candidate=record-only handshake=rustls cpu={profile}");
    compare::run();
    if std::env::args().nth(1).is_none() {
        record_peer::check::<record::Aes<16>>();
        record_peer::check::<record::Aes<32>>();
        record_peer::check::<record::ChaCha>();
    }
}

#[cfg(feature = "allocations")]
#[path = "../serial-reference/allocations.rs"]
mod counter;
#[cfg(all(
    not(feature = "allocations"),
    any(
        windows,
        all(
            target_os = "linux",
            any(target_arch = "x86_64", target_arch = "x86", target_arch = "aarch64")
        )
    )
))]
#[path = "../serial-reference/cycles.rs"]
mod counter;

mod compare {
    use super::record::{Aes, ChaCha, Error, Receiver, Sender, Version};
    use super::record_peer::Suite;
    use rustls::{
        ContentType, ProtocolVersion, SupportedCipherSuite,
        crypto::{aws_lc_rs::cipher_suite::*, cipher::*},
    };
    use std::hint::black_box;

    struct Reference {
        tx: Box<dyn MessageEncrypter>,
        rx: Box<dyn MessageDecrypter>,
        seq: u64,
    }

    impl Reference {
        fn new<C: Suite>(v: Version, key: &mut [u8; 32], iv: [u8; 12]) -> Self {
            let (enc, dec) = if C::LEN == 16 {
                let (enc, dec) = super::record_peer::short_keys();
                key[..16].copy_from_slice(enc.as_ref());
                (enc, dec)
            } else {
                let bytes = *key;
                (AeadKey::from(bytes), AeadKey::from(bytes))
            };
            let (tx, rx) = match v {
                Version::Tls12 => {
                    let suite = if !C::EXPLICIT_NONCE {
                        TLS_ECDHE_ECDSA_WITH_CHACHA20_POLY1305_SHA256
                    } else if C::LEN == 16 {
                        TLS_ECDHE_ECDSA_WITH_AES_128_GCM_SHA256
                    } else {
                        TLS_ECDHE_ECDSA_WITH_AES_256_GCM_SHA384
                    };
                    let SupportedCipherSuite::Tls12(s) = suite else {
                        unreachable!()
                    };
                    let (fixed, extra) = iv.split_at(if C::EXPLICIT_NONCE { 4 } else { 12 });
                    (
                        s.aead_alg.encrypter(enc, fixed, extra),
                        s.aead_alg.decrypter(dec, fixed),
                    )
                }
                Version::Tls13 => {
                    let suite = if !C::EXPLICIT_NONCE {
                        TLS13_CHACHA20_POLY1305_SHA256
                    } else if C::LEN == 16 {
                        TLS13_AES_128_GCM_SHA256
                    } else {
                        TLS13_AES_256_GCM_SHA384
                    };
                    let a = suite.tls13().unwrap().aead_alg;
                    (a.encrypter(enc, iv.into()), a.decrypter(dec, iv.into()))
                }
            };
            Self { tx, rx, seq: 0 }
        }

        fn seal(&mut self, kind: u8, data: &[u8]) -> Vec<u8> {
            let msg = OutboundPlainMessage {
                typ: kind.into(),
                version: ProtocolVersion::TLSv1_2,
                payload: data.into(),
            };
            let res = self.tx.encrypt(msg, self.seq).unwrap().encode();
            self.seq += 1;
            res
        }

        fn open<'a>(&mut self, wire: &'a mut [u8]) -> Result<(u8, &'a [u8]), rustls::Error> {
            let msg = InboundOpaqueMessage::new(
                ContentType::from(wire[0]),
                ProtocolVersion::TLSv1_2,
                &mut wire[5..],
            );
            let result = self.rx.decrypt(msg, self.seq - 1)?;
            Ok((result.typ.into(), result.payload))
        }
    }

    fn check<C: Suite>(v: Version) {
        let mut buffer = [0; 16413];
        let mut state = 0x8ac2459f06b128adu64;
        let mut byte = |_| {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            state as u8
        };
        for trial in 0..4 {
            let mut key: [u8; 32] = core::array::from_fn(&mut byte);
            let iv = core::array::from_fn(&mut byte);
            let input: [u8; 16384] = core::array::from_fn(&mut byte);
            let mut old = Reference::new::<C>(v, &mut key, iv);
            let mut tx = Sender::<C>::new(v, &key[..C::LEN], iv, 0)
                .expect("missing CPU support for this cipher");
            let mut rx = Receiver::<C>::new(v, &key[..C::LEN], iv, 0).unwrap();
            assert_eq!(
                tx.seal(23, &input, &mut buffer[..10]),
                Err(Error::ShortBuffer)
            );
            assert_eq!(tx.seal(23, &[0; 16385], &mut buffer), Err(Error::TooLong));
            // Include boundaries after the 128-byte narrow and 192-byte
            // wide prefixes, including the last full groups at the limit.
            let boundaries = [
                639, 640, 641, 703, 704, 705, 1023, 1024, 1025, 1215, 1216, 1217, 4095, 4096, 4097,
                16063, 16064, 16065, 16255, 16256, 16257, 16382, 16383, 16384,
            ];
            for n in (0..=512).chain(boundaries) {
                let kind = 21 + ((n + trial) % 3) as u8;
                let data = &input[..n];
                let mut reference = old.seal(kind, data);
                let wire = tx.seal(kind, data, &mut buffer).unwrap();
                assert_eq!(reference, wire, "{v:?} wire mismatch, length {n}");
                assert_eq!(rx.open(&mut reference), Ok((kind, data)));
                assert_eq!(old.open(wire).unwrap(), (kind, data));
            }
            let mut old = Reference::new::<C>(v, &mut key, iv);
            let good = old.seal(23, &input[..145]);
            for offset in 5..good.len() {
                let mut bad = good.clone();
                bad[offset] ^= 0x40;
                let mut rx = Receiver::<C>::new(v, &key[..C::LEN], iv, 0).unwrap();
                assert!(old.open(&mut bad.clone()).is_err());
                assert_eq!(rx.open(&mut bad), Err(Error::BadTag));
                let start = if v == Version::Tls13 || !C::EXPLICIT_NONCE {
                    5
                } else {
                    13
                };
                assert!(bad[start..bad.len() - 16].iter().all(|&x| x == 0));
                assert_eq!(rx.open(&mut good.clone()), Err(Error::KeyExhausted));
            }
            for n in 0..good.len() {
                let mut rx = Receiver::<C>::new(v, &key[..C::LEN], iv, 0).unwrap();
                assert!(rx.open(&mut good[..n].to_vec()).is_err());
            }
            let mut rx = Receiver::<C>::new(v, &key[..C::LEN], iv, 0).unwrap();
            rx.open(&mut good.clone()).unwrap();
            assert_eq!(rx.open(&mut good.clone()), Err(Error::BadTag));

            // Exercise the high sequence bytes and the bulk authentication
            // path with corruption on either side of block boundaries.
            let seq = C::MAX_RECORDS - 1;
            old.seq = seq;
            let good = old.seal(23, &input);
            let mut tx = Sender::<C>::new(v, &key[..C::LEN], iv, seq).unwrap();
            assert_eq!(tx.seal(23, &input, &mut buffer).unwrap(), good);
            for offset in [5, 197, 708, 709, 1219, 16069, good.len() - 1] {
                let mut bad = good.clone();
                bad[offset] ^= 1;
                let mut rx = Receiver::<C>::new(v, &key[..C::LEN], iv, seq).unwrap();
                assert!(old.open(&mut bad.clone()).is_err());
                assert_eq!(rx.open(&mut bad), Err(Error::BadTag));
            }
        }
        eprintln!("{v:?}: {} differential checks passed", C::NAME);
    }

    #[cfg(any(
        windows,
        all(
            target_os = "linux",
            any(target_arch = "x86_64", target_arch = "x86", target_arch = "aarch64")
        )
    ))]
    fn measure<C: Suite>(v: Version, n: usize) {
        let input = vec![0x5a; n];
        let mut buf = super::record::Buffer::new();
        let mut key = [0x73; 32];
        let iv = [0x11; 12];
        let mut old = Reference::new::<C>(v, &mut key, iv);
        let mut tx = Sender::<C>::new(v, &key[..C::LEN], iv, 0).unwrap();
        let mut rx = Receiver::<C>::new(v, &key[..C::LEN], iv, 0).unwrap();
        let label = format!("{v:?}_{}_{n}", C::NAME).to_lowercase();
        super::counter::compare(
            &label,
            if n > 1024 { 256 } else { 4096 },
            || {
                let mut wire = old.seal(23, black_box(&input));
                let result = old.open(black_box(&mut wire)).unwrap();
                black_box(result);
            },
            || {
                let wire = tx.seal(23, black_box(&input), buf.wire::<C>(v)).unwrap();
                let result = rx.open(black_box(wire)).unwrap();
                black_box(result);
            },
        );
    }

    pub fn run() {
        for v in [Version::Tls12, Version::Tls13] {
            check::<Aes<16>>(v);
            check::<Aes<32>>(v);
            check::<ChaCha>(v);
            #[cfg(any(
                windows,
                all(
                    target_os = "linux",
                    any(target_arch = "x86_64", target_arch = "x86", target_arch = "aarch64")
                )
            ))]
            if std::env::args().nth(1).is_some() {
                measure::<Aes<16>>(v, 64);
                measure::<Aes<16>>(v, 16384);
                measure::<Aes<32>>(v, 64);
                measure::<Aes<32>>(v, 16384);
                measure::<ChaCha>(v, 64);
                measure::<ChaCha>(v, 16384);
            }
        }
    }
}
