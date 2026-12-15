//! Ordered cipher suite offers and version-specific connections.
use super::*;
use rustls::{ClientConfig, HandshakeKind, RootCertStore, client::Resumption, crypto::aws_lc_rs};
use tickets::vector;

pub(crate) fn clients(ca: &[u8], ids: &[u16], resume: bool) -> (Reference, Candidate) {
    let mut provider = aws_lc_rs::default_provider();
    let all = std::mem::take(&mut provider.cipher_suites);
    provider.cipher_suites = ids
        .iter()
        .map(|&id| *all.iter().find(|s| u16::from(s.suite()) == id).unwrap())
        .collect();
    let mut roots = RootCertStore::empty();
    roots.add(ca.into()).unwrap();
    let mut config = ClientConfig::builder_with_provider(Arc::new(provider))
        .with_safe_default_protocol_versions()
        .unwrap()
        .with_root_certificates(roots)
        .with_no_client_auth();
    if !resume {
        config.resumption = Resumption::disabled();
    }
    let new = deadlib_net::ConnectorBuilder::default()
        .with_root_certificates([ca])
        .unwrap()
        .cipher_suites(ids)
        .unwrap()
        .resumption(resume)
        .build();
    (Reference(Arc::new(config)), Candidate(Arc::new(new)))
}

#[derive(Debug, PartialEq)]
struct Offer {
    session_len: usize,
    suites: Vec<u8>,
    extensions: Vec<(u16, Vec<u8>)>,
}
fn offer(client: &impl Client) -> Offer {
    let mut peer = Peer::new(vec![], vec![], usize::MAX);
    peer.run(client);
    let bytes = retry::message(&peer.writes[0]);
    let mut fields = &bytes[38..];
    let session_len = vector(&mut fields, 1).len();
    let suites = vector(&mut fields, 2).to_vec();
    assert_eq!(vector(&mut fields, 1), [0]);
    let mut exts = vector(&mut fields, 2);
    assert!(fields.is_empty());
    let mut extensions = vec![];
    while !exts.is_empty() {
        let id = u16::from_be_bytes(exts[..2].try_into().unwrap());
        exts = &exts[2..];
        let mut data = vector(&mut exts, 2);
        // Keep group order and lengths, excluding the random public values.
        let mut value = Vec::new();
        if id == 51 {
            let mut keys = vector(&mut data, 2);
            while !keys.is_empty() {
                value.extend_from_slice(&keys[..4]);
                keys = &keys[2..];
                vector(&mut keys, 2);
            }
            assert!(data.is_empty());
        } else {
            value.extend_from_slice(data);
        }
        extensions.push((id, value));
    }
    extensions.sort_unstable();
    Offer {
        session_len,
        suites,
        extensions,
    }
}
fn connect(client: &impl Client, cfg: &Arc<ServerConfig>) -> (HandshakeKind, u16) {
    checks::exchange(
        |tcp| {
            let mut s = tls(tcp, cfg);
            s.read_exact(&mut [0]).unwrap();
            checks::reply(&mut s, b"r");
            (
                s.conn.handshake_kind().unwrap(),
                u16::from(s.conn.negotiated_cipher_suite().unwrap().suite()),
            )
        },
        |addr| {
            let mut s = client.open("localhost", dial(addr)).unwrap();
            checks::reply(&mut s, b"p");
            let mut reply = [0];
            s.read_exact(&mut reply).unwrap();
            assert_eq!(reply, *b"r");
        },
    )
    .0
}
pub(crate) fn check(ca: &'static [u8]) {
    let mut count = 0;
    for ids in [
        &[][..],
        &[0],
        &[0xff],
        &[0x1302, 0x1302],
        &[0xc02b, 0x1301, 0xffff],
    ] {
        let error = |e: io::Error| (e.kind(), e.to_string());
        let a = reference_net::TlsConfigBuilder::default()
            .cipher_suites(ids)
            .err()
            .unwrap();
        let b = deadlib_net::ConnectorBuilder::default()
            .cipher_suites(ids)
            .err()
            .unwrap();
        assert_eq!(a.kind(), io::ErrorKind::InvalidInput);
        assert_eq!(error(a), error(b));
        count += 1;
    }
    let tls12 = server(&version::TLS12);
    let tls13 = server(&version::TLS13);
    for ids in [
        &[0x1301][..],
        &[0x1302],
        &[0x1303],
        &[0xc02b, 0xc02f],
        &[0xc030, 0xc02c],
        &[0xcca9, 0xcca8],
        &[
            0xcca8, 0x1303, 0xc02b, 0x1301, 0xcca9, 0x1302, 0xc030, 0xc02c, 0xc02f,
        ],
    ] {
        let is12 = ids.iter().any(|&v| v > 0x1303);
        let is13 = ids.iter().any(|&v| v <= 0x1303);
        for resume in [false, true] {
            let (old, new) = clients(ca, ids, resume);
            let config = deadlib_net::TlsConfigBuilder::default()
                .with_root_certificates([ca])
                .unwrap()
                .cipher_suites(ids)
                .unwrap()
                .resumption(resume)
                .build();
            let shared = Candidate(Arc::new(config));
            let expected = offer(&old);
            assert_eq!(offer(&new), expected, "ids={ids:x?}, resume={resume}");
            assert_eq!(offer(&shared), expected);
            count += 2;
            for (supported, cfg) in [(is12, &tls12), (is13, &tls13)] {
                if !supported {
                    continue;
                }
                for round in 0..2 {
                    let expected = connect(&old, cfg);
                    assert!(ids.contains(&expected.1));
                    assert_eq!(
                        expected.0,
                        if round == 1 && resume {
                            HandshakeKind::Resumed
                        } else {
                            HandshakeKind::Full
                        }
                    );
                    assert_eq!(connect(&new, cfg), expected);
                    assert_eq!(connect(&shared, cfg), expected);
                    count += 2;
                }
            }
        }
    }
    let retry_peer = hints::peer(aws_lc_rs::kx_group::X25519, 0);
    for id in [0x1301, 0x1302, 0x1303] {
        let (old, new) = clients(ca, &[id], true);
        let expected = connect(&old, &retry_peer);
        assert_eq!(expected, (HandshakeKind::FullWithHelloRetryRequest, id));
        assert_eq!(connect(&new, &retry_peer), expected);
        count += 1;
    }
    let version = &[0, 43, 0, 2, 3, 4];
    for ids in [&[0xc02b][..], &[0x1303], &[0xc02b, 0x1303]] {
        let (old, new) = clients(ca, ids, true);
        let id = if ids.contains(&0x1303) {
            &[0; 32][..]
        } else {
            &[]
        };
        for msg in [
            hello(&[], false, 0xc02c, &[]),
            hello(id, false, 0x1301, version),
            hello(
                id,
                true,
                0x1301,
                &[&version[..], &field(&X25519.to_be_bytes())].concat(),
            ),
        ] {
            let mut peer = Peer::new(msg, vec![], usize::MAX);
            let a = retry::observe(&old, &mut peer);
            let b = retry::observe(&new, &mut peer);
            assert_eq!(a.0, io::ErrorKind::InvalidData);
            assert_eq!(a, b, "ids={ids:x?}");
            count += 1;
        }
    }
    eprintln!("{count} cipher suite comparisons passed");
}
