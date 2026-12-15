//! Offline alert comparisons with the pinned Rustls client.
use super::*;
use std::io;

struct Script<'a>(&'a [u8], &'a mut Option<[u8; 7]>);
impl Read for Script<'_> {
    fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
        self.0.read(out)
    }
}
impl Write for Script<'_> {
    fn write(&mut self, data: &[u8]) -> io::Result<usize> {
        if data.first() == Some(&21) {
            assert!(self.1.replace(data.try_into().unwrap()).is_none());
        }
        Ok(data.len())
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

pub(super) fn handshake_error(
    client: &impl Client,
    data: &[u8],
) -> (Option<[u8; 7]>, (io::ErrorKind, String)) {
    let mut reply = None;
    let err = client
        .open("localhost", Script(data, &mut reply))
        .and_then(|mut s| s.flush())
        .unwrap_err();
    (reply, describe(err))
}

fn packet(payload: &[u8]) -> Vec<u8> {
    let mut record = vec![21, 3, 3, 0, payload.len() as u8];
    record.extend_from_slice(payload);
    record
}

fn describe(e: io::Error) -> (io::ErrorKind, String) {
    (e.kind(), e.to_string())
}
const HANDSHAKE_FAILURE: [u8; 7] = [21, 3, 3, 0, 2, 2, 40];

fn scenarios() -> [(&'static str, Vec<u8>); 4] {
    let mut warned = packet(&[1, 100]);
    warned.extend(HANDSHAKE_FAILURE);
    [
        ("fatal", HANDSHAKE_FAILURE.to_vec()),
        ("warning_then_fatal", warned),
        ("warning_limit", packet(&[1, 90]).repeat(5)),
        ("malformed", packet(&[2])),
    ]
}

pub(super) fn initial() {
    let old = Reference::new(None, false);
    let new = Candidate::new(None, false);
    let mut count = 0;
    let mut check = |data: &[u8]| {
        let expected = handshake_error(&old, data);
        assert_eq!(handshake_error(&new, data), expected, "{data:?}");
        count += 1;
    };
    for code in [
        0, 3, 10, 20, 21, 22, 30, 40, 41, 42, 43, 44, 45, 46, 47, 48, 49, 50, 51, 60, 70, 71, 80,
        86, 90, 100, 109, 110, 111, 112, 113, 114, 115, 116, 120, 121, 255,
    ] {
        check(&packet(&[2, code]));
    }
    for payload in [
        &[][..],
        &[2],
        &[0, 0],
        &[3, 40],
        &[1, 0],
        &[1, 90],
        &[2, 40, 0],
        &[2, 40, 1, 0],
    ] {
        check(&packet(payload));
    }
    for n in 1..=5 {
        let mut data = packet(&[1, 100]).repeat(n);
        data.extend(HANDSHAKE_FAILURE);
        check(&data);
    }
    let mut interleaved = vec![22, 3, 3, 0, 2, 2, 0];
    interleaved.extend(packet(&[1, 90]));
    check(&interleaved);

    for data in [
        &[0][..],
        &[0, 3, 3, 0, 1, 1],
        &[25, 3, 3, 0, 1, 1],
        &[24, 3, 3, 0, 1, 1],
        &[22, 2, 3],
        &[22, 2, 3, 0, 1, 1],
        &[22, 3, 3, 0, 0],
        &[20, 3, 3, 0, 0],
        &[22, 3, 3, 72, 0],
        &[23, 3, 3, 255, 255],
        &[23, 3, 3, 0, 1, 1],
        &[23, 3, 3, 0, 0],
        &[20, 3, 3, 0, 1, 1],
        &[20, 3, 3, 0, 1, 0],
    ] {
        check(data);
    }
    eprintln!("{count} initial record comparisons passed");
}

// Rustls negotiates a fresh local server connection per case. Consume the
// server before emitting the test records, so there is just one writer.
fn send_records(
    tcp: TcpStream,
    server: &Arc<ServerConfig>,
    kind: rustls::ContentType,
    records: &[&[u8]],
    edit: fn(&mut Vec<u8>),
) -> Option<[u8; 2]> {
    use rustls::{
        ConnectionTrafficSecrets, ContentType, ProtocolVersion, SupportedCipherSuite,
        crypto::cipher::{InboundOpaqueMessage, OutboundPlainMessage},
    };
    let mut stream = tls(tcp, server);
    stream.read_exact(&mut [0]).unwrap();
    stream.flush().unwrap();
    let suite = stream.conn.negotiated_cipher_suite().unwrap();
    let keys = stream.conn.dangerous_extract_secrets().unwrap();
    let (seq, secret) = keys.tx;
    let ConnectionTrafficSecrets::Chacha20Poly1305 { key, iv } = secret else {
        panic!("expected ChaCha20")
    };
    let mut tx = match suite {
        SupportedCipherSuite::Tls12(s) => s.aead_alg.encrypter(key, iv.as_ref(), &[]),
        SupportedCipherSuite::Tls13(s) => s.aead_alg.encrypter(key, iv),
    };
    let mut wire = Vec::new();
    for (i, payload) in records.iter().copied().chain([&b"x"[..]]).enumerate() {
        let msg = OutboundPlainMessage {
            typ: if i == records.len() {
                ContentType::ApplicationData
            } else {
                kind
            },
            version: ProtocolVersion::TLSv1_2,
            payload: payload.into(),
        };
        wire.extend(tx.encrypt(msg, seq + i as u64).unwrap().encode());
    }
    edit(&mut wire);
    stream.sock.write_all(&wire).unwrap();
    // Keep the socket open until the client has examined all records.
    let mut header = [0; 5];
    match stream.sock.read(&mut header[..1]) {
        Ok(0) => return None,
        Err(e) if e.kind() == io::ErrorKind::ConnectionReset => return None,
        result => assert_eq!(result.unwrap(), 1),
    }
    stream.sock.read_exact(&mut header[1..]).unwrap();
    let len = u16::from_be_bytes([header[3], header[4]]) as usize;
    let mut buf = [0; 64];
    stream.sock.read_exact(&mut buf[..len]).unwrap();
    let (seq, secret) = keys.rx;
    let ConnectionTrafficSecrets::Chacha20Poly1305 { key, iv } = secret else {
        panic!("expected ChaCha20")
    };
    let mut rx = match suite {
        SupportedCipherSuite::Tls12(s) => s.aead_alg.decrypter(key, iv.as_ref()),
        SupportedCipherSuite::Tls13(s) => s.aead_alg.decrypter(key, iv),
    };
    assert_eq!(&header[1..3], &[3, 3]);
    let msg =
        InboundOpaqueMessage::new(header[0].into(), ProtocolVersion::TLSv1_2, &mut buf[..len]);
    let plain = rx.decrypt(msg, seq).unwrap();
    assert_eq!(plain.typ, ContentType::Alert);
    Some(plain.payload.try_into().unwrap())
}

type Outcome = (Option<[u8; 2]>, Result<usize, (io::ErrorKind, String)>);
pub(super) fn receive(
    client: &impl Client,
    server: &Arc<ServerConfig>,
    kind: rustls::ContentType,
    cases: &[&[u8]],
) -> Outcome {
    receive_edited(client, server, kind, cases, |_| {})
}

fn receive_edited(
    client: &impl Client,
    server: &Arc<ServerConfig>,
    kind: rustls::ContentType,
    cases: &[&[u8]],
    edit: fn(&mut Vec<u8>),
) -> Outcome {
    // Keep the receiving socket alive until the peer has drained the reply.
    // Dropping it with an unread suffix can reset the connection on Windows.
    let (done, drained) = std::sync::mpsc::channel();
    checks::exchange(
        move |tcp| {
            let reply = send_records(tcp, server, kind, cases, edit);
            done.send(()).unwrap();
            reply
        },
        |addr| {
            let tcp = dial(addr);
            let mut s = client.open("localhost", &tcp).unwrap();
            checks::reply(&mut s, b"p");
            let mut out = [0];
            let result = s.read(&mut out).map_err(describe);
            if result.is_err() {
                assert_eq!(out, [0]);
            }
            if result == Ok(1) {
                assert_eq!(out, *b"x");
                s.flush().unwrap();
            }
            if result == Ok(0) {
                assert_eq!(s.read(&mut out).unwrap(), 0);
            }
            tcp.shutdown(std::net::Shutdown::Write).unwrap();
            drained.recv_timeout(LIMIT).unwrap();
            result
        },
    )
}

pub(super) fn established(ca: &'static [u8], version: &'static rustls::SupportedProtocolVersion) {
    let old = Reference::new(Some(ca), false);
    let new = Candidate::new(Some(ca), false);
    use rustls::CipherSuite::*;
    // Use the sequence-number based ChaCha20 encrypter so the test peer
    // can start at the next unused sequence number after Finished.
    let mut provider = rustls::crypto::aws_lc_rs::default_provider();
    provider.cipher_suites.retain(|s| {
        matches!(
            s.suite(),
            TLS13_CHACHA20_POLY1305_SHA256
                | TLS_ECDHE_RSA_WITH_CHACHA20_POLY1305_SHA256
                | TLS_ECDHE_ECDSA_WITH_CHACHA20_POLY1305_SHA256
        )
    });
    let mut server = server_with_provider(version, provider);
    Arc::get_mut(&mut server).unwrap().enable_secret_extraction = true;
    let mut count = 0;
    let mut check = |cases: &[&[u8]]| {
        let expected = receive(&old, &server, rustls::ContentType::Alert, cases);
        assert_eq!(
            receive(&new, &server, rustls::ContentType::Alert, cases),
            expected,
            "{cases:?}"
        );
        count += 1;
    };
    for msg in [
        &[][..],
        &[1, 0],
        &[2, 0],
        &[0, 0],
        &[1, 90],
        &[1, 100],
        &[1, 112],
        &[2, 40],
        &[2, 120],
        &[2, 255],
        &[2],
        &[2, 40, 0],
    ] {
        check(&[msg]);
    }
    check(&[&[1, 90][..]; 4]);
    check(&[&[1, 90][..]; 5]);
    check(&[&[1, 90], &[1, 0]]);
    eprintln!("{count} encrypted alert comparisons passed");
    let mut count = 0;
    let mut compare = |cases: &[&[u8]]| {
        let expected = receive(&old, &server, rustls::ContentType::Handshake, cases);
        assert_eq!(
            receive(&new, &server, rustls::ContentType::Handshake, cases),
            expected,
            "{cases:?}"
        );
        count += 1;
    };
    if version.version == rustls::ProtocolVersion::TLSv1_2 {
        compare(&[&[0, 0, 0, 0]]);
        compare(&[&[0, 0], &[0, 0]]);
        compare(&[&[0, 0, 0, 0], &[0, 0, 0, 0]]);
        compare(&[&[0, 0, 0, 0, 0, 0, 0, 0]]);
        compare(&[&[0, 0, 0, 1, 1]]);
    } else {
        compare(&[&[24, 0, 0, 0]]);
        compare(&[&[24, 0, 0, 1, 2]]);
        compare(&[&[24, 0, 0, 2, 1, 0]]);
        compare(&[&[24, 0, 0, 1, 0, 24, 0, 0, 1, 0]]);
        compare(&[&[24, 0, 0, 1, 1, 24]]);
        compare(&[&[24, 0], &[0, 1, 255]]);
    }
    eprintln!("{count} encrypted post-handshake comparisons passed");
    use rustls::ContentType::*;
    let mut count = 0;
    let mut compare_record = |name: &str, kind, data: &[&[u8]], edit: fn(&mut Vec<u8>)| {
        let expected = receive_edited(&old, &server, kind, data, edit);
        assert_eq!(
            receive_edited(&new, &server, kind, data, edit),
            expected,
            "{name}"
        );
        count += 1;
    };
    compare_record("bad-tag", ApplicationData, &[], |v| {
        *v.last_mut().unwrap() ^= 1
    });
    compare_record("bad-body", ApplicationData, &[], |v| v[5] ^= 1);
    compare_record("short-tag", ApplicationData, &[], |v| {
        v.truncate(19);
        v[4] = 14;
    });
    compare_record("empty-app", ApplicationData, &[], |v| {
        v.truncate(5);
        v[4] = 0;
    });
    compare_record("unknown-type", ApplicationData, &[], |v| v[0] = 255);
    compare_record("bad-major", ApplicationData, &[], |v| v[1] = 2);
    compare_record("large-header", ApplicationData, &[], |v| v[3] = 72);
    compare_record("large-body", ApplicationData, &[], |v| {
        v.resize(16432, 0);
        v[3..5].copy_from_slice(&16427u16.to_be_bytes());
    });
    compare_record("empty-handshake", Handshake, &[], |v| {
        v.truncate(5);
        v[0] = 22;
        v[4] = 0;
    });
    compare_record("ccs", ChangeCipherSpec, &[], |v| {
        *v = vec![20, 3, 3, 0, 1, 1]
    });
    compare_record("wrong-ccs", ChangeCipherSpec, &[], |v| {
        *v = vec![20, 3, 3, 0, 1, 0]
    });
    compare_record("empty32", ApplicationData, &[&[][..]; 32], |_| {});
    compare_record("empty33", ApplicationData, &[&[][..]; 33], |_| {});
    compare_record("oversize", ApplicationData, &[&[5; 16385]], |_| {});
    if version.version == rustls::ProtocolVersion::TLSv1_3 {
        super::tickets::check(ca, &server);
        compare_record("protected-ccs", ChangeCipherSpec, &[&[1]], |_| {});
        compare_record("padding", rustls::ContentType::Unknown(0), &[&[0]], |_| {});
        compare_record(
            "unknown-inner",
            rustls::ContentType::Unknown(255),
            &[&[0]],
            |_| {},
        );
    }
    eprintln!("{count} record rejection comparisons passed");
}

#[cfg(any(windows, all(target_os = "linux", target_arch = "x86_64")))]
pub(super) fn measure() {
    use std::hint::black_box;
    let old = Reference::new(None, false);
    let new = Candidate::new(None, false);
    for (name, data) in scenarios() {
        bench::counter::compare(
            name,
            4,
            || {
                black_box(handshake_error(&old, &data));
            },
            || {
                black_box(handshake_error(&new, &data));
            },
        );
    }
}

#[test]
fn warning_logs_match_reference() {
    fn capture(client: &impl Client) -> Vec<String> {
        let mut data = packet(&[1, 100]);
        data.extend(packet(&[1, 90]));
        data.extend(packet(&[1, 255]));
        data.extend(HANDSHAKE_FAILURE);
        configuration::warnings(|| {
            let _ = handshake_error(client, &data);
        })
    }
    let expected = capture(&Reference::new(None, false));
    assert_eq!(expected.len(), 2 + usize::from(cfg!(debug_assertions)));
    assert_eq!(capture(&Candidate::new(None, false)), expected);
}
