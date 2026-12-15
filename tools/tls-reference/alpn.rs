//! Exercise ALPN selection and failure with disposable local peers.
use super::*;

pub(super) fn clients(ca: &[u8], names: &[Vec<u8>], resume: bool) -> (Reference, Candidate) {
    let mut old = configuration::reference(ca, true, resume, b"http/1.1");
    Arc::get_mut(&mut old.0).unwrap().alpn_protocols = names.to_vec();
    let refs: Vec<_> = names.iter().map(Vec::as_slice).collect();
    let new = deadlib_net::Connector::builder()
        .with_root_certificates([ca])
        .unwrap()
        .alpn_protocols(&refs)
        .unwrap()
        .resumption(resume)
        .build();
    (old, Candidate(Arc::new(new)))
}

fn echo(s: &mut (impl Read + Write)) {
    checks::reply(s, b"p");
    let mut out = [0];
    s.read_exact(&mut out).unwrap();
    assert_eq!(&out, b"p");
}

fn selected(
    config: &Arc<ServerConfig>,
    client: impl FnOnce(SocketAddr) -> Option<Vec<u8>>,
) -> (Option<Vec<u8>>, rustls::HandshakeKind) {
    let ((name, kind), local) = checks::exchange(
        |tcp| {
            let mut s = tls(tcp, config);
            let mut byte = [0];
            s.read_exact(&mut byte).unwrap();
            checks::reply(&mut s, &byte);
            (
                s.conn.alpn_protocol().map(<[u8]>::to_vec),
                s.conn.handshake_kind().unwrap(),
            )
        },
        client,
    );
    assert_eq!(name, local);
    (name, kind)
}

pub(super) fn check(ca: &'static [u8]) {
    let mut count = 0;
    for version in [&version::TLS12, &version::TLS13] {
        let peer = server(version);
        for wide in [false, true] {
            let mut names = vec![b"h2".to_vec(), b"http/1.1".to_vec(), b"h2".to_vec()];
            if wide {
                names.extend((0..66).map(|id| vec![id; 255]));
            }
            names.push(b"binary\0\xff".to_vec());
            let (old, new) = clients(ca, &names, true);
            for order in [
                vec![1, 0],
                vec![0, 1],
                vec![],
                vec![names.len() - 1],
                vec![names.len() - 2],
                vec![0],
            ] {
                let mut config = (*peer).clone();
                config.alpn_protocols = order.iter().map(|&i| names[i].clone()).collect();
                let config = Arc::new(config);
                let a = selected(&config, |addr| {
                    let conn = rustls::ClientConnection::new(
                        old.0.clone(),
                        "localhost".try_into().unwrap(),
                    )
                    .unwrap();
                    let mut stream = rustls::StreamOwned::new(conn, dial(addr));
                    echo(&mut stream);
                    stream.conn.alpn_protocol().map(<[u8]>::to_vec)
                });
                let b = selected(&config, |addr| {
                    let mut stream = new.0.connect("localhost", dial(addr)).unwrap();
                    echo(&mut stream);
                    stream.alpn().map(<[u8]>::to_vec)
                });
                assert_eq!(a, b);
                assert_eq!(a.0, order.first().map(|&i| names[i].clone()));
                count += 1;
            }
            let mut other = (*peer).clone();
            other.alpn_protocols = vec![b"absent".to_vec()];
            let other = Arc::new(other);
            assert_eq!(
                checks::rejection(&old, &other, "localhost"),
                checks::rejection(&new, &other, "localhost")
            );
            count += 1;
        }
    }
    let peer = flight::encrypted_peer();
    for names in [vec![], vec![b"h2".to_vec()]] {
        let (old, new) = clients(ca, &names, false);
        let mut cases: Vec<_> = [
            &[0, 3, 2, b'z', b'z'][..],
            &[],
            &[0],
            &[0, 2, 1],
            &[0, 0],
            &[0, 1, 0],
            &[0, 6, 2, b'h', b'2', 2, b'h', b'2'],
            &[0, 2, 2, b'h'],
            &[0, 3, 2, b'h', b'2', 0],
        ]
        .into_iter()
        .map(|value| {
            let mut field = vec![0, 16, 0, value.len() as u8];
            field.extend(value);
            field
        })
        .collect();
        cases.push([0, 16, 0, 5, 0, 3, 2, b'h', b'2'].repeat(2));
        for fields in cases {
            let data = legacy(&fields);
            let a = alerts::handshake_error(&old, &data);
            let b = alerts::handshake_error(&new, &data);
            assert_eq!(a, b, "TLS 1.2 offer {names:?}, fields {fields:?}");
            let mut body = (fields.len() as u16).to_be_bytes().to_vec();
            body.extend(&fields);
            flight::with_body(8, &body, || {
                let a = auth::observe(&old, &peer, 16384);
                let b = auth::observe(&new, &peer, 16384);
                assert_eq!(a, b, "TLS 1.3 offer {names:?}, fields {fields:?}");
            });
            count += 2;
        }
    }
    assert_eq!(count, 68);
    eprintln!("{count} alpn checks passed");
}

fn legacy(fields: &[u8]) -> Vec<u8> {
    let n = fields.len() as u8;
    let mut wire = vec![22, 3, 3, 0, n + 44, 2, 0, 0, n + 40, 3, 3];
    wire.extend([7; 32]);
    wire.extend([0, 0xc0, 0x2f, 0, 0, n]);
    wire.extend(fields);
    wire
}
