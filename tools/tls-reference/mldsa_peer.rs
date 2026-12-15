//! Generate temporary ML-DSA certificate chains with the pinned provider.
//! The OpenSSL bundled with Git on Windows predates ML-DSA.
use rustls::{SignatureScheme, crypto::aws_lc_rs::default_provider, pki_types::PrivatePkcs8KeyDer};

fn der(tag: u8, parts: &[&[u8]]) -> Vec<u8> {
    let len: usize = parts.iter().map(|p| p.len()).sum();
    let mut data = vec![tag];
    match len {
        0..=127 => data.push(len as u8),
        128..=255 => data.extend([129, len as u8]),
        _ => {
            data.push(130);
            data.extend(u16::try_from(len).unwrap().to_be_bytes());
        }
    }
    for p in parts {
        data.extend_from_slice(p);
    }
    data
}

pub fn issue(id: u16) -> (Vec<u8>, Vec<u8>, Vec<u8>) {
    let provider = default_provider();
    assert!((0x0904..=0x0906).contains(&id));
    let alg = der(
        48,
        &[&[6, 9, 96, 134, 72, 1, 101, 3, 4, 3, 17 + (id - 0x0904) as u8]],
    );
    let generate = || {
        let mut seed = [0; 32];
        provider.secure_random.fill(&mut seed).unwrap();
        let pk = der(48, &[&[2, 1, 0], &alg, &der(4, &[&der(128, &[&seed])])]);
        let key = provider
            .key_provider
            .load_private_key(PrivatePkcs8KeyDer::from(pk.clone()).into())
            .unwrap();
        (key, pk)
    };
    let (issuer, _) = generate();
    let (leaf, key) = generate();
    let signer = issuer.choose_scheme(&[SignatureScheme::from(id)]).unwrap();
    let name = |s: &[u8]| {
        der(
            48,
            &[&der(49, &[&der(48, &[&[6, 3, 85, 4, 3], &der(12, &[s])])])],
        )
    };
    let ca = name(b"DeadSync local test CA");
    let validity = der(
        48,
        &[&der(23, &[b"200101000000Z"]), &der(23, &[b"491231235959Z"])],
    );
    let sign = |serial: u8, subject: &[u8], spki: &[u8], extension: &[u8]| {
        let body = der(
            48,
            &[
                &[160, 3, 2, 1, 2, 2, 1, serial],
                &alg,
                &ca,
                &validity,
                subject,
                spki,
                &der(163, &[&der(48, &[extension])]),
            ],
        );
        let sig = signer.sign(&body).unwrap();
        der(48, &[&body, &alg, &der(3, &[&[0], &sig])])
    };
    let root = sign(
        1,
        &ca,
        issuer.public_key().unwrap().as_ref(),
        &der(
            48,
            &[&[6, 3, 85, 29, 19, 1, 1, 255, 4, 5, 48, 3, 1, 1, 255]],
        ),
    );
    let san = der(
        48,
        &[
            &[6, 3, 85, 29, 17],
            &der(4, &[&der(48, &[&der(130, &[b"localhost"])])]),
        ],
    );
    let end = sign(
        2,
        &name(b"localhost"),
        leaf.public_key().unwrap().as_ref(),
        &san,
    );
    (root, end, key)
}
