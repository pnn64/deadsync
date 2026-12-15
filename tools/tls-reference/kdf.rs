//! Offline checks against the configured Rustls SHA, HMAC, HKDF and PRF providers.
#[cfg(feature = "allocations")]
#[path = "../serial-reference/allocations.rs"]
mod counter;
#[cfg(all(
    not(feature = "allocations"),
    any(windows, all(target_arch = "x86_64", target_os = "linux"))
))]
#[path = "../serial-reference/cycles.rs"]
mod counter;
#[path = "../../crates/deadlib-net/src/tls/kdf.rs"]
mod kdf;

use deadlib_hash::{Sha256, Sha384};
use kdf::{Digest, Hkdf, Hmac, LengthError};
use rustls::{
    SupportedCipherSuite,
    crypto::{aws_lc_rs::cipher_suite::*, tls13::OkmBlock},
};
use std::hint::black_box;

fn run<H: Digest>(tls13: SupportedCipherSuite, tls12: SupportedCipherSuite) {
    let suite = tls13.tls13().unwrap();
    let hash = suite.common.hash_provider;
    let hkdf = suite.hkdf_provider;
    let SupportedCipherSuite::Tls12(suite) = tls12 else {
        panic!()
    };
    let prf = suite.prf_provider;
    assert_eq!(H::LEN, hash.output_len());
    let name = format!("sha{}", H::LEN * 8);
    let mut state = 0x70bdac8757a0921au64;
    let data: [u8; 16385] = std::array::from_fn(|_| {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        state as u8
    });
    let key = &data[..H::LEN];
    let ikm = &data[128..160];
    let context = &data[160..160 + H::LEN];
    let secret = OkmBlock::new(key);
    let mac = Hmac::<H>::new(key);
    for n in (0..=512).chain([1023, 1024, 1025, 4095, 4096, 4097, 16383, 16384]) {
        let msg = &data[1..1 + n];
        let mut h = H::default();
        for part in msg.chunks(37) {
            h.absorb(part);
        }
        assert_eq!(h.finish().as_ref(), hash.hash(msg).as_ref());
        let (a, b) = msg.split_at(n / 2);
        assert_eq!(
            mac.sign(&[a, &[], b]).as_ref(),
            hkdf.hmac_sign(&secret, msg).as_ref()
        );
    }
    for salt in [
        None,
        Some(&data[..0]),
        Some(key),
        Some(&data[..H::BLOCK]),
        Some(&data[..H::BLOCK + 1]),
        Some(&data[..257]),
    ] {
        for input in [&[][..], ikm, &data[..260]] {
            let reference = hkdf.extract_from_secret(salt, input);
            let candidate = Hkdf::<H>::extract(salt, input);
            for len in [
                0,
                1,
                H::LEN - 1,
                H::LEN,
                H::LEN + 1,
                2 * H::LEN + 1,
                255 * H::LEN,
                255 * H::LEN + 1,
            ] {
                let info: &[&[u8]] = &[b"part one", b"", context, b"part three"];
                let mut a = vec![0xda; len];
                let mut b = a.clone();
                assert_eq!(
                    reference.expand_slice(info, &mut a).is_ok(),
                    candidate.expand(info, &mut b).is_ok()
                );
                assert_eq!(a, b);
            }
        }
    }
    let seed = &data[64..128];
    for n in [1, 12, 32, 48, 72, 88, 128, 255] {
        let mut a = vec![0; n];
        let mut b = vec![0; n];
        prf.for_secret(&mut a, key, b"key expansion", seed);
        mac.prf(b"key expansion", seed, &mut b);
        assert_eq!(a, b);
    }
    let raw: H::Output = {
        let mut h = H::default();
        h.absorb(&data[..197]);
        h.finish()
    };
    let reference = hkdf.expander_for_okm(&OkmBlock::new(raw.as_ref()));
    let expander = Hkdf::<H>::from_secret(&raw);
    for (label, n) in [
        (&b"key"[..], 16),
        (b"iv", 12),
        (b"finished", H::LEN),
        (b"c hs traffic", H::LEN),
        (b"s ap traffic", H::LEN),
        (b"derived", H::LEN),
    ] {
        for ctx in [&[][..], context] {
            let mut info = vec![0, n as u8, 6 + label.len() as u8];
            info.extend_from_slice(b"tls13 ");
            info.extend_from_slice(label);
            info.push(ctx.len() as u8);
            info.extend_from_slice(ctx);
            let mut a = vec![0; n];
            let mut b = vec![0; n];
            reference.expand_slice(&[&info], &mut a).unwrap();
            expander.expand_label(label, ctx, &mut b).unwrap();
            assert_eq!(a, b);
        }
    }
    assert_eq!(
        expander.expand_label(&[0; 250], context, &mut [0; 16]),
        Err(LengthError)
    );
    eprintln!("{name} digest, HMAC, HKDF, TLS 1.2 PRF and TLS 1.3 labels passed");
    if std::env::args().nth(1).is_none() {
        return;
    }

    #[cfg(any(windows, all(target_arch = "x86_64", target_os = "linux")))]
    {
        for size in [64, 4096] {
            let msg = &data[..size];
            counter::compare(
                &format!("{name}_hash_{size}"),
                if size == 64 { 1536 } else { 96 },
                || {
                    black_box(hash.hash(black_box(msg)));
                },
                || {
                    let mut h = H::default();
                    h.absorb(black_box(msg));
                    black_box(h.finish());
                },
            );
        }
        counter::compare(
            &format!("{name}_hmac"),
            768,
            || {
                black_box(hkdf.hmac_sign(black_box(&secret), black_box(context)));
            },
            || {
                black_box(Hmac::<H>::new(black_box(key)).sign(&[black_box(context)]));
            },
        );
        let mut a = [0u8; 88];
        let mut b = a;
        let info: &[&[u8]] = &[
            &[0, H::LEN as u8, 18],
            b"tls13 ",
            b"c hs traffic",
            &[H::LEN as u8],
            context,
        ];
        counter::compare(
            &format!("{name}_hkdf"),
            384,
            || {
                hkdf.extract_from_secret(Some(black_box(key)), black_box(ikm))
                    .expand_slice(black_box(info), &mut a[..H::LEN])
                    .unwrap();
                black_box(&a[..H::LEN]);
            },
            || {
                Hkdf::<H>::extract(Some(black_box(key)), black_box(ikm))
                    .expand(black_box(info), &mut b[..H::LEN])
                    .unwrap();
                black_box(&b[..H::LEN]);
            },
        );
        assert_eq!(a, b);
        counter::compare(
            &format!("{name}_prf"),
            192,
            || {
                prf.for_secret(&mut a, black_box(key), b"key expansion", black_box(seed));
                black_box(&a);
            },
            || {
                Hmac::<H>::new(black_box(key)).prf(b"key expansion", black_box(seed), &mut b);
                black_box(&b);
            },
        );
        assert_eq!(a, b);
    }
}

fn main() {
    if std::env::var_os("REQUIRE_TLS_CANDIDATE").is_some() {
        std::process::exit(2);
    }
    eprintln!("reference=rustls candidate=key-derivation-only");
    run::<Sha256>(
        TLS13_AES_128_GCM_SHA256,
        TLS_ECDHE_ECDSA_WITH_AES_128_GCM_SHA256,
    );
    run::<Sha384>(
        TLS13_AES_256_GCM_SHA384,
        TLS_ECDHE_ECDSA_WITH_AES_256_GCM_SHA384,
    );
}
