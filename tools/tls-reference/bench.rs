//! Only the client runs on the measured thread. Keep the loopback server
//! outside the Rust heap counters and check the negotiated handshake kind.
use super::*;
use rustls::HandshakeKind;
use std::thread;

#[cfg(feature = "allocations")]
#[path = "../serial-reference/allocations.rs"]
pub(super) mod counter;
#[cfg(not(feature = "allocations"))]
#[path = "../serial-reference/cycles.rs"]
pub(super) mod counter;

fn ping<const N: usize>(s: &mut (impl Read + Write)) {
    s.write_all(&[0x5a; N]).unwrap();
    s.flush().unwrap();
    let mut buf = [0; N];
    s.read_exact(&mut buf).unwrap();
    assert_eq!(buf, [0x5a; N]);
}

#[derive(Clone, Copy)]
enum Reconnect<'a> {
    Renewal(&'a Arc<ServerConfig>),
    Full,
    RetryOnce,
    Rotate(usize),
    Resume,
}
fn handshakes(
    label: &str,
    config: &Arc<ServerConfig>,
    mode: Reconnect<'_>,
    old: Reference,
    new: Candidate,
) {
    let (listener, addr) = listen();
    thread::scope(|scope| {
        scope.spawn(|| {
            for i in 0.. {
                let tcp = socket(listener.accept().unwrap().0);
                if tcp.peek(&mut [0]).unwrap() == 0 {
                    break;
                }
                let peer = match mode {
                    Reconnect::Renewal(after) if i >= 2 => after,
                    _ => config,
                };
                let mut s = tls(tcp, peer);
                let mut byte = [0];
                s.read_exact(&mut byte).unwrap();
                let kind = match mode {
                    Reconnect::RetryOnce if i < 2 => HandshakeKind::FullWithHelloRetryRequest,
                    Reconnect::Resume | Reconnect::Renewal(_) if i >= 2 => HandshakeKind::Resumed,
                    // Two independent caches, primed with 32 hosts each.
                    // Cycling 33 names evicts the next one before each lookup.
                    Reconnect::Rotate(32) if i >= 64 => HandshakeKind::Resumed,
                    _ => HandshakeKind::Full,
                };
                assert_eq!(s.conn.handshake_kind(), Some(kind));
                if let [selected] = peer.alpn_protocols.as_slice() {
                    assert_eq!(s.conn.alpn_protocol(), Some(selected.as_slice()));
                }
                s.write_all(&byte).unwrap();
                s.flush().unwrap();
            }
        });
        if let Reconnect::Rotate(n) = mode {
            let names: Vec<_> = (0..n).map(|i| format!("h{i:02}.cache.test")).collect();
            let mut a = names.iter().cycle();
            let mut b = a.clone();
            let mut run_old = || ping::<1>(&mut old.open(a.next().unwrap(), dial(addr)).unwrap());
            let mut run_new = || ping::<1>(&mut new.open(b.next().unwrap(), dial(addr)).unwrap());
            #[cfg(feature = "allocations")]
            {
                let fill = format!("{label}_fill");
                counter::measure(&fill, "old", 32, &mut run_old);
                counter::measure(&fill, "new", 32, &mut run_new);
            }
            #[cfg(not(feature = "allocations"))]
            for _ in 0..32 {
                run_old();
                run_new();
            }
            let count = if cfg!(feature = "allocations") { 32 } else { 4 };
            counter::compare(label, count, run_old, run_new);
            drop(dial(addr));
            return;
        }
        let run_old = || ping::<1>(&mut old.open("localhost", dial(addr)).unwrap());
        let run_new = || ping::<1>(&mut new.open("localhost", dial(addr)).unwrap());
        run_old();
        run_new();
        // A resumed TLS 1.3 handshake may receive more tickets than it
        // consumes. Track cache fill separately from steady-state growth.
        if matches!(mode, Reconnect::Resume) {
            #[cfg(feature = "allocations")]
            {
                let fill = format!("{label}_fill");
                counter::measure(&fill, "old", 8, &mut { run_old });
                counter::measure(&fill, "new", 8, &mut { run_new });
            }
            #[cfg(not(feature = "allocations"))]
            for _ in 0..8 {
                run_old();
                run_new();
            }
        }
        let count = if cfg!(feature = "allocations") { 32 } else { 4 };
        counter::compare(label, count, run_old, run_new);
        drop(dial(addr));
    });
}

// Full connections with either a damaged application record or unexpected
// handshake messages. The server verifies the encrypted alert off-thread.
fn rejected(
    label: &str,
    ca: &'static [u8],
    config: &Arc<ServerConfig>,
    post: Option<(&[&[u8]], rustls::AlertDescription)>,
) {
    fn attempt(client: &impl Client, addr: SocketAddr, bad_tag: bool) {
        let mut s = client.open("localhost", dial(addr)).unwrap();
        checks::reply(&mut s, b"p");
        let mut out = [0];
        let err = s.read(&mut out).unwrap_err();
        assert_eq!(err.kind(), std::io::ErrorKind::InvalidData);
        if bad_tag {
            assert_eq!(err.to_string(), "cannot decrypt peer's message");
        }
        assert_eq!(out, [0]);
    }

    let old = Reference::new(Some(ca), false);
    let new = Candidate::new(Some(ca), false);
    let (listener, addr) = listen();
    thread::scope(|scope| {
        scope.spawn(|| {
            loop {
                let tcp = socket(listener.accept().unwrap().0);
                if tcp.peek(&mut [0]).unwrap() == 0 {
                    break;
                }
                let mut s = tls(tcp, config);
                let mut byte = [0];
                s.read_exact(&mut byte).unwrap();
                s.flush().unwrap();
                assert_eq!(byte, *b"p");
                let expected = if let Some((records, code)) = post {
                    flight::post(&mut s.conn, records).unwrap();
                    s.flush().unwrap();
                    code
                } else {
                    s.conn.writer().write_all(&byte).unwrap();
                    let mut encoded = Vec::new();
                    while s.conn.wants_write() {
                        s.conn.write_tls(&mut encoded).unwrap();
                    }
                    *encoded.last_mut().unwrap() ^= 1;
                    s.sock.write_all(&encoded).unwrap();
                    rustls::AlertDescription::BadRecordMac
                };
                let err = s.read(&mut byte).unwrap_err();
                assert!(matches!(
                    err.get_ref()
                        .and_then(|e| e.downcast_ref::<rustls::Error>()),
                    Some(rustls::Error::AlertReceived(code)) if *code==expected
                ));
            }
        });
        let n = if post.is_some() && cfg!(feature = "allocations") {
            32
        } else {
            4
        };
        counter::compare(
            label,
            n,
            || attempt(&old, addr, post.is_none()),
            || attempt(&new, addr, post.is_none()),
        );
        drop(dial(addr));
    });
}

fn invalid_request(label: &str, ca: &'static [u8], tls12: bool) {
    use rustls::AlertDescription::{DecodeError, HandshakeFailure};
    let (schemes, expected) = if tls12 {
        (&[][..], DecodeError)
    } else {
        (&[0x0401][..], HandshakeFailure)
    };
    let config = auth::peer(ca, tls12, schemes, 1, false);
    rejected_handshake(label, Some(ca), &config, "localhost", expected);
}

fn rejected_handshake(
    label: &str,
    ca: Option<&'static [u8]>,
    config: &Arc<ServerConfig>,
    host: &str,
    expected: rustls::AlertDescription,
) {
    rejected_flight(label, ca, config, host, expected, None);
}

#[derive(Clone, Copy)]
enum Replacement<'a> {
    Body(u8, &'a [u8]),
    Message(u8, &'a [u8]),
}

fn rejected_flight(
    label: &str,
    ca: Option<&'static [u8]>,
    config: &Arc<ServerConfig>,
    host: &str,
    expected: rustls::AlertDescription,
    replacement: Option<Replacement<'_>>,
) {
    let old = Reference::new(ca, false);
    let new = Candidate::new(ca, false);
    let (listener, addr) = listen();
    fn attempt(client: &impl Client, addr: SocketAddr, host: &str) {
        let err = client
            .open(host, dial(addr))
            .and_then(|mut s| s.flush())
            .unwrap_err();
        assert_eq!(err.kind(), std::io::ErrorKind::InvalidData);
    }
    thread::scope(|scope| {
        scope.spawn(|| {
            let serve = || {
                loop {
                    let tcp = socket(listener.accept().unwrap().0);
                    if tcp.peek(&mut [0]).unwrap() == 0 {
                        break;
                    }
                    let mut s = tls(tcp, config);
                    if let Some(
                        Replacement::Body(11..=14 | 22, _) | Replacement::Message(11..=14 | 22, _),
                    ) = replacement
                    {
                        // Buffer the first flight so the TLS 1.2 cleartext
                        // handshake can be changed before the socket write.
                        while !s.conn.wants_write() {
                            assert_ne!(s.conn.read_tls(&mut s.sock).unwrap(), 0);
                            s.conn.process_new_packets().unwrap();
                        }
                        let mut flight = Vec::new();
                        while s.conn.wants_write() {
                            s.conn.write_tls(&mut flight).unwrap();
                        }
                        flight::legacy(&mut flight);
                        s.sock.write_all(&flight).unwrap();
                    }
                    let err = s.read(&mut [0]).unwrap_err();
                    assert!(
                        matches!(err.get_ref().and_then(|e| e.downcast_ref::<rustls::Error>()),
                Some(rustls::Error::AlertReceived(code)) if *code == expected),
                        "{err:?}"
                    );
                }
            };
            match replacement {
                Some(Replacement::Body(kind, body)) => flight::with_body(kind, body, serve),
                Some(Replacement::Message(kind, msg)) => flight::with_message(kind, msg, serve),
                None => serve(),
            }
        });
        let count = if cfg!(feature = "allocations") { 32 } else { 4 };
        counter::compare(
            label,
            count,
            || attempt(&old, addr, host),
            || attempt(&new, addr, host),
        );
        drop(dial(addr));
    });
}

fn records<const N: usize>(
    label: &str,
    ca: &'static [u8],
    config: &Arc<ServerConfig>,
    updates: usize,
) {
    thread::scope(|scope| {
        let start = || {
            let (listener, addr) = listen();
            scope.spawn(move || {
                let mut s = tls(socket(listener.accept().unwrap().0), config);
                let mut buf = [0; N];
                loop {
                    s.read_exact(&mut buf).unwrap();
                    if buf[0] == 0 {
                        break;
                    }
                    for _ in 0..updates {
                        s.conn.refresh_traffic_keys().unwrap();
                    }
                    s.write_all(&buf).unwrap();
                    s.flush().unwrap();
                }
            });
            dial(addr)
        };
        let reference = Reference::new(Some(ca), false);
        let candidate = Candidate::new(Some(ca), false);
        let mut a = reference.open("localhost", start()).unwrap();
        let mut b = candidate.open("localhost", start()).unwrap();
        ping::<N>(&mut a);
        ping::<N>(&mut b);
        counter::compare(label, 32, || ping::<N>(&mut a), || ping::<N>(&mut b));
        a.write_all(&[0; N]).unwrap();
        a.flush().unwrap();
        b.write_all(&[0; N]).unwrap();
        b.flush().unwrap();
    });
}

// No server version has been selected yet. Compare the cost of reserving
// a connection separately from sending its initial ClientHello.
fn opening(ca: &'static [u8]) {
    use std::{hint::black_box, io};

    struct Sink;
    impl Read for Sink {
        fn read(&mut self, _: &mut [u8]) -> io::Result<usize> {
            Err(io::ErrorKind::ConnectionReset.into())
        }
    }
    impl Write for Sink {
        fn write(&mut self, data: &[u8]) -> io::Result<usize> {
            Ok(black_box(data).len())
        }
        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }
    fn attempt(client: &impl Client, send: bool) {
        let mut s = client.open(black_box("localhost"), Sink).unwrap();
        if send {
            assert_eq!(
                s.flush().unwrap_err().kind(),
                io::ErrorKind::ConnectionReset
            );
        }
        drop(black_box(s));
    }
    let old = Reference::new(Some(ca), true);
    let new = Candidate::new(Some(ca), true);
    for (name, send) in [("open_drop", false), ("open_send", true)] {
        counter::compare(name, 32, || attempt(&old, send), || attempt(&new, send));
    }
}

fn paused(label: &str, retry: bool, ca: &'static [u8], config: &Arc<ServerConfig>) {
    let renew = label == "tls12_renew";
    let old = Reference::new(Some(ca), renew);
    let new = Candidate::new(Some(ca), renew);
    let (listener, addr) = listen();
    thread::scope(|scope| {
        scope.spawn(|| {
            for i in 0.. {
                let tcp = socket(listener.accept().unwrap().0);
                if tcp.peek(&mut [0]).unwrap() == 0 {
                    break;
                }
                let mut s = tls(tcp, config);
                let mut byte = [0];
                s.read_exact(&mut byte).unwrap();
                assert_eq!(byte, *b"p");
                let expected = if renew && i >= 2 {
                    HandshakeKind::Resumed
                } else if retry {
                    HandshakeKind::FullWithHelloRetryRequest
                } else {
                    HandshakeKind::Full
                };
                assert_eq!(s.conn.handshake_kind(), Some(expected));
                checks::reply(&mut s, b"r");
            }
        });
        let n = if cfg!(feature = "allocations") { 32 } else { 4 };
        if renew {
            // Prime separate caches before timing abbreviated handshakes.
            protected_io::attempt(&old, addr, true).unwrap();
            protected_io::attempt(&new, addr, true).unwrap();
        }
        if !retry {
            let tls12 = label.starts_with("tls12");
            for (part, app) in [("flight", false), ("application", true)] {
                counter::compare(
                    &format!("{label}_queued_{part}"),
                    n,
                    || pending::flight::attempt_queued(&old, addr, tls12, app),
                    || pending::flight::attempt_queued(&new, addr, tls12, app),
                );
            }
            counter::compare(
                &format!("{label}_flight_stall"),
                n,
                || protected_io::stalled::attempt_stalled(&old, addr),
                || protected_io::stalled::attempt_stalled(&new, addr),
            );
            let stop = checks::Stop::Zero(12, 3);
            counter::compare(
                &format!("{label}_flight_zero"),
                n,
                || checks::stalled_client(&old, addr, true, stop),
                || checks::stalled_client(&new, addr, true, stop),
            );
        }
        if label == "tls12" || renew {
            counter::compare(
                &format!("{label}_flight_read"),
                n,
                || protected_io::attempt(&old, addr, true).unwrap(),
                || protected_io::attempt(&new, addr, true).unwrap(),
            );
            let stop = checks::Stop::Write(12, std::io::ErrorKind::TimedOut, 2);
            counter::compare(
                &format!("{label}_flight_send"),
                n,
                || checks::stalled_client(&old, addr, true, stop),
                || checks::stalled_client(&new, addr, true, stop),
            );
            if renew {
                drop(dial(addr));
                return;
            }
        }
        if !retry {
            for (name, write) in [("first_write", true), ("first_read", false)] {
                counter::compare(
                    &format!("{label}_{name}"),
                    n,
                    || pending::attempt(&old, addr, 12, write),
                    || pending::attempt(&new, addr, 12, write),
                );
            }
            counter::compare(
                &format!("{label}_paused"),
                n,
                || checks::paused_client(&old, addr, 12),
                || checks::paused_client(&new, addr, 12),
            );
        }
        if label == "tls13" {
            counter::compare(
                "tls13_protected_read",
                n,
                || protected_io::attempt(&old, addr, false).unwrap(),
                || protected_io::attempt(&new, addr, false).unwrap(),
            );
            let stop = checks::Stop::Write(12, std::io::ErrorKind::TimedOut, 2);
            counter::compare(
                "tls13_finished_send",
                n,
                || checks::stalled_client(&old, addr, true, stop),
                || checks::stalled_client(&new, addr, true, stop),
            );
            let stop = checks::Stop::BlockedWrite(12);
            counter::compare(
                "tls13_blocked_send",
                n,
                || checks::stalled_client(&old, addr, true, stop),
                || checks::stalled_client(&new, addr, true, stop),
            );
        }
        for repeats in [1, 3] {
            let stop = checks::Stop::Zero(12, repeats);
            counter::compare(
                &format!("{label}_hello_zero_{repeats}"),
                n,
                || checks::stalled_client(&old, addr, retry, stop),
                || checks::stalled_client(&new, addr, retry, stop),
            );
        }
        let stop = checks::Stop::Write(12, std::io::ErrorKind::WouldBlock, 2);
        counter::compare(
            &format!("{label}_send"),
            n,
            || checks::stalled_client(&old, addr, retry, stop),
            || checks::stalled_client(&new, addr, retry, stop),
        );
        drop(dial(addr));
    });
}

pub fn measure(name: &str, ca: &'static [u8], config: &Arc<ServerConfig>) {
    if std::env::args().nth(2).as_deref() == Some("paused") {
        if name == "tls12" {
            opening(ca);
            failed::measure_initial();
        }
        paused(name, false, ca, config);
        if name == "tls13" {
            let retry = hints::peer(rustls::crypto::aws_lc_rs::kx_group::X25519, 0);
            paused("tls13_retry", true, ca, &retry);
        } else {
            let keys = rustls::crypto::aws_lc_rs::Ticketer::new().unwrap();
            paused(
                "tls12_renew",
                false,
                ca,
                &renewal::peer(config, &keys, 60, false),
            );
        }
        return;
    }
    if std::env::args().nth(2).as_deref() == Some("applications") {
        applications::run(name, ca, config);
        return;
    }
    if std::env::args().nth(2).as_deref() == Some("configuration") {
        use std::hint::black_box;
        let old = |resume| configuration::configured(ca, false, resume, b"http/1.1");
        let new = |resume| configuration::native(ca, false, resume, b"http/1.1");
        if name == "tls12" {
            configuration::roots::measure(ca);
            counter::compare(
                "private_roots",
                1024,
                || {
                    black_box(old(true));
                },
                || {
                    black_box(new(true));
                },
            );
            counter::compare(
                "extended_roots",
                256,
                || {
                    black_box(checks::reference_config(ca));
                },
                || {
                    black_box(Arc::new(
                        deadlib_net::ConnectorBuilder::default()
                            .add_root_certificate(ca)
                            .unwrap()
                            .build(),
                    ));
                },
            );
        }
        let mut server = (**config).clone();
        server.alpn_protocols = vec![b"http/1.1".to_vec()];
        let server = Arc::new(server);
        for (kind, resume) in [("full", false), ("resumed", true)] {
            handshakes(
                &format!("{name}_{kind}"),
                &server,
                if resume {
                    Reconnect::Resume
                } else {
                    Reconnect::Full
                },
                old(resume),
                new(resume),
            );
            let now = rustls::pki_types::UnixTime::now().as_secs();
            let clock = || configuration::clock::Clock::new(now, Some(now), 0);
            handshakes(
                &format!("{name}_clock_{kind}"),
                config,
                if resume {
                    Reconnect::Resume
                } else {
                    Reconnect::Full
                },
                clock().reference(ca, resume),
                clock().native(ca, resume),
            );
            for (cipher, ids) in [
                (
                    "aes128",
                    if name == "tls12" {
                        &[0xc02b, 0xc02f][..]
                    } else {
                        &[0x1301]
                    },
                ),
                (
                    "aes256",
                    if name == "tls12" {
                        &[0xc02c, 0xc030][..]
                    } else {
                        &[0x1302]
                    },
                ),
                (
                    "chacha",
                    if name == "tls12" {
                        &[0xcca9, 0xcca8][..]
                    } else {
                        &[0x1303]
                    },
                ),
            ] {
                let (old, new) = keyshare13::suites::clients(ca, ids, resume);
                handshakes(
                    &format!("{name}_only_{cipher}_{kind}"),
                    config,
                    if resume {
                        Reconnect::Resume
                    } else {
                        Reconnect::Full
                    },
                    old,
                    new,
                );
            }
        }
        return;
    }
    for (kind, resume) in [("full", false), ("resumed", true)] {
        handshakes(
            &format!("{name}_{kind}"),
            config,
            if resume {
                Reconnect::Resume
            } else {
                Reconnect::Full
            },
            Reference::new(Some(ca), resume),
            Candidate::new(Some(ca), resume),
        );
    }
    records::<64>(&format!("{name}_64"), ca, config, 0);
    records::<16384>(&format!("{name}_16384"), ca, config, 0);
    if name == "tls13" && std::env::args().nth(2).as_deref() == Some("bounds") {
        keyshare13::bounds::measure();
    }
    if name == "tls13" && std::env::args().nth(2).as_deref() == Some("misplaced") {
        keyshare13::misplaced::measure();
    }
    if std::env::args().nth(2).as_deref() == Some("ordering") {
        use rustls::AlertDescription::{DecodeError, UnexpectedMessage};
        let legacy = name == "tls12";
        let peer = flight::protected_peer(legacy, flight::Cipher::Aes128);
        let cases = if legacy {
            keyshare13::ordering::measure();
            [
                ("done", 14, post::FINISHED, UnexpectedMessage),
                ("finished", 20, &[14, 0, 0, 0][..], UnexpectedMessage),
            ]
        } else {
            [
                ("certificate", 11, post::FINISHED, UnexpectedMessage),
                ("proof", 15, post::SHORT, DecodeError),
            ]
        };
        for (case, target, msg, expected) in cases {
            rejected_flight(
                &format!("{name}_ordering_{case}"),
                Some(ca),
                &peer,
                "localhost",
                expected,
                Some(Replacement::Message(target, msg)),
            );
        }
    }
    if name == "tls13" && std::env::args().nth(2).as_deref() == Some("encrypted") {
        use rustls::AlertDescription::{DecodeError, IllegalParameter, UnsupportedExtension};
        let peer = flight::encrypted_peer();
        let inputs = encrypted::cases();
        for (case, expected) in [
            ("sni_data", DecodeError),
            ("unoffered", UnsupportedExtension),
            ("version", UnsupportedExtension),
            ("key_short", DecodeError),
            ("ech_suites", DecodeError),
            ("late_duplicate", IllegalParameter),
        ] {
            let body = &inputs.iter().find(|(id, _)| *id == case).unwrap().1;
            rejected_flight(
                &format!("tls13_encrypted_{case}"),
                Some(ca),
                &peer,
                "localhost",
                expected,
                Some(Replacement::Body(8, body)),
            );
        }
    }
    if name == "tls13" && std::env::args().nth(2).as_deref() == Some("negotiation") {
        keyshare13::negotiation::measure();
    }
    if name == "tls12"
        && let Some(mode @ ("resumption" | "ccs")) = std::env::args().nth(2).as_deref()
    {
        keyshare13::resumption::measure(ca, mode == "ccs");
    }
    if name == "tls13" && std::env::args().nth(2).as_deref() == Some("selection") {
        keyshare13::selection::measure(ca);
    }
    if name == "tls13" && std::env::args().nth(2).as_deref() == Some("retry") {
        keyshare13::retry::measure();
    }
    if name == "tls13" && std::env::args().nth(2).as_deref() == Some("keyshare") {
        keyshare13::measure();
    }
    if name == "tls12" && std::env::args().nth(2).as_deref() == Some("keyshare") {
        use rustls::AlertDescription::{DecodeError, IllegalParameter};
        use rustls::crypto::aws_lc_rs::kx_group::{SECP256R1, SECP384R1, X25519};
        for (case, group) in [("x25519", X25519), ("p256", SECP256R1), ("p384", SECP384R1)] {
            handshakes(
                &format!("{name}_{case}"),
                &keyshare::peer(group),
                Reconnect::Full,
                Reference::new(Some(ca), false),
                Candidate::new(Some(ca), false),
            );
        }
        for (case, group) in [
            ("bad_x25519", &keyshare::X_ZERO),
            ("bad_p256", &keyshare::P256_BAD),
            ("bad_p384", &keyshare::P384_BAD),
            ("unoffered", &keyshare::UNSUPPORTED),
        ] {
            rejected_handshake(
                &format!("{name}_{case}"),
                Some(ca),
                &keyshare::peer(group),
                "localhost",
                IllegalParameter,
            );
        }
        rejected_flight(
            "tls12_done",
            Some(ca),
            config,
            "localhost",
            DecodeError,
            Some(Replacement::Body(14, &[1])),
        );
    }
    if std::env::args().nth(2).as_deref() == Some("requests") {
        use rustls::AlertDescription::{DecodeError, IllegalParameter};
        let tls12 = name == "tls12";
        handshakes(
            &format!("{name}_names128"),
            &auth::peer(ca, tls12, &[0x0403, 0x0804], 128, false),
            Reconnect::Full,
            Reference::new(Some(ca), false),
            Candidate::new(Some(ca), false),
        );
        let peer = auth::request_peer(ca, tls12);
        let (body, expected) = if tls12 {
            (vec![1, 1, 0, 1, 4, 0, 0], DecodeError)
        } else {
            (requests::duplicate(), IllegalParameter)
        };
        for (case, data, alert) in [
            ("late_name", requests::late_name(tls12), DecodeError),
            ("empty_list", requests::empty_list(tls12), DecodeError),
            ("request_error", body, expected),
        ] {
            rejected_flight(
                &format!("{name}_{case}"),
                Some(ca),
                &peer,
                "localhost",
                alert,
                Some(Replacement::Body(13, &data)),
            );
        }
    }
    if std::env::args().nth(2).as_deref() == Some("certwire") {
        let tls12 = name == "tls12";
        let target = if tls12 {
            config.clone()
        } else {
            flight::protected_peer(false, flight::Cipher::Aes256)
        };
        let stapled = certificates::status_peer(&target);
        handshakes(
            &format!("{name}_stapled"),
            &stapled,
            Reconnect::Full,
            Reference::new(Some(ca), false),
            Candidate::new(Some(ca), false),
        );
        let offset = usize::from(tls12);
        let (kind, body) = certwire::status(tls12, &[1, 0, 0, 2, 1]);
        for (case, peer, kind, data) in [
            ("cert_limit", &target, 11, &[0, 1, 0, 1][offset..]),
            (
                "cert_short",
                &target,
                11,
                &[0, 0, 0, 4, 0, 0, 2, 0][offset..],
            ),
            ("status_short", &stapled, kind, body.as_slice()),
        ] {
            rejected_flight(
                &format!("{name}_{case}"),
                Some(ca),
                peer,
                "localhost",
                rustls::AlertDescription::DecodeError,
                Some(Replacement::Body(kind, data)),
            );
        }
    }
    if std::env::args().nth(2).as_deref() == Some("finished") {
        use flight::Cipher::{Aes128, Aes256, ChaCha};
        let tls12 = name == "tls12";
        for (case, cipher, len) in [
            ("finish128", Aes128, if tls12 { 12 } else { 32 }),
            ("finish256", Aes256, if tls12 { 12 } else { 48 }),
            ("finish_chacha", ChaCha, if tls12 { 12 } else { 32 }),
            ("finish_short", Aes256, if tls12 { 11 } else { 47 }),
        ] {
            let server = flight::protected_peer(tls12, cipher);
            rejected_flight(
                &format!("{name}_{case}"),
                Some(ca),
                &server,
                "localhost",
                rustls::AlertDescription::DecryptError,
                Some(Replacement::Body(20, &[0; 48][..len])),
            );
        }
    }
    if std::env::args().nth(2).as_deref() == Some("schemes") {
        use rustls::AlertDescription::{DecodeError, DecryptError, IllegalParameter};
        for (case, id, expected) in [
            ("unknown_scheme", 0xfefe, IllegalParameter),
            ("legacy_scheme", 0x0203, IllegalParameter),
            ("wrong_key", 0x0807, DecryptError),
        ] {
            let server = proofs::peer(
                config,
                proofs::Proof::Scheme(id),
                vec![std::fs::read("leaf.der").unwrap()],
            );
            rejected_handshake(
                &format!("{name}_{case}"),
                Some(ca),
                &server,
                "localhost",
                expected,
            );
        }
        let (kind, server) = if name == "tls12" {
            (12, config.clone())
        } else {
            (15, flight::encrypted_peer())
        };
        rejected_flight(
            &format!("{name}_truncated"),
            Some(ca),
            &server,
            "localhost",
            DecodeError,
            Some(Replacement::Body(kind, &[4, 3, 0, 2, 1])),
        );
    }
    if std::env::args().nth(2).as_deref() == Some("proofs") {
        use proofs::Proof;
        use rustls::AlertDescription::{CertificateExpired, DecryptError};
        for (case, proof) in [("changed", Proof::Changed), ("short", Proof::Short)] {
            let server = proofs::peer(config, proof, vec![std::fs::read("leaf.der").unwrap()]);
            rejected_handshake(
                &format!("{name}_{case}"),
                Some(ca),
                &server,
                "localhost",
                DecryptError,
            );
        }
        for (case, expected) in [("broken", DecryptError), ("reversed", CertificateExpired)] {
            let server =
                certificates::peer(config, vec![std::fs::read(format!("{case}.der")).unwrap()]);
            rejected_handshake(
                &format!("{name}_{case}"),
                Some(ca),
                &server,
                "localhost",
                expected,
            );
        }
    }
    if std::env::args().nth(2).as_deref() == Some("policy") {
        use rustls::AlertDescription::{CertificateUnknown, UnsupportedCertificate};
        for case in ["permitted", "alternate"] {
            let server = certificates::peer(config, certificates::policy_chain(case));
            handshakes(
                &format!("{name}_{case}"),
                &server,
                Reconnect::Full,
                Reference::new(Some(ca), false),
                Candidate::new(Some(ca), false),
            );
        }
        for (case, expected) in [
            ("other", UnsupportedCertificate),
            ("outside", CertificateUnknown),
        ] {
            let server = certificates::peer(config, certificates::policy_chain(case));
            rejected_handshake(
                &format!("{name}_{case}"),
                Some(ca),
                &server,
                "localhost",
                expected,
            );
        }
    }
    if std::env::args().nth(2).as_deref() == Some("certificates") {
        use rustls::AlertDescription::{BadCertificate, CertificateExpired, UnknownCA};
        handshakes(
            &format!("{name}_chain"),
            &certificates::peer(config, certificates::chain()),
            Reconnect::Full,
            Reference::new(Some(ca), false),
            Candidate::new(Some(ca), false),
        );
        rejected_handshake(
            &format!("{name}_unknown"),
            None,
            config,
            "localhost",
            UnknownCA,
        );
        rejected_handshake(
            &format!("{name}_name"),
            Some(ca),
            config,
            "wrong.test",
            BadCertificate,
        );
        let expired = certificates::peer(config, vec![std::fs::read("expired.der").unwrap()]);
        rejected_handshake(
            &format!("{name}_expired"),
            Some(ca),
            &expired,
            "localhost",
            CertificateExpired,
        );
    }
    if std::env::args().nth(2).as_deref() == Some("alpn") {
        for count in [2, 128] {
            let names: Vec<_> = (0..count)
                .map(|id| format!("proto-{id:03}").into_bytes())
                .collect();
            let mut peer = (**config).clone();
            peer.alpn_protocols = vec![names[count - 1].clone()];
            let peer = Arc::new(peer);
            for (kind, resume) in [("full", false), ("resumed", true)] {
                let (old, new) = alpn::clients(ca, &names, resume);
                handshakes(
                    &format!("{name}_alpn_{count}_{kind}"),
                    &peer,
                    if resume {
                        Reconnect::Resume
                    } else {
                        Reconnect::Full
                    },
                    old,
                    new,
                );
            }
        }
    }
    if std::env::args().nth(2).as_deref() == Some("auth") {
        let tls12 = name == "tls12";
        for names in [1, 128] {
            handshakes(
                &format!("{name}_request_{names}"),
                &auth::peer(ca, tls12, &[0x0401, 0x0403, 0x0804], names, false),
                Reconnect::Full,
                Reference::new(Some(ca), false),
                Candidate::new(Some(ca), false),
            );
        }
        invalid_request(&format!("{name}_request_reject"), ca, tls12);
    }
    if name == "tls12" && std::env::args().nth(2).as_deref() == Some("renewal") {
        use rustls::crypto::aws_lc_rs::{Ticketer, cipher_suite::*, default_provider};
        for (label, suite, empty) in [
            (
                "renew_aes128",
                TLS_ECDHE_ECDSA_WITH_AES_128_GCM_SHA256,
                false,
            ),
            (
                "renew_aes256",
                TLS_ECDHE_ECDSA_WITH_AES_256_GCM_SHA384,
                false,
            ),
            (
                "renew_chacha",
                TLS_ECDHE_ECDSA_WITH_CHACHA20_POLY1305_SHA256,
                false,
            ),
            ("renew_empty", TLS_ECDHE_ECDSA_WITH_AES_128_GCM_SHA256, true),
        ] {
            let mut provider = default_provider();
            provider.cipher_suites = vec![suite];
            let base = server_with_provider(&version::TLS12, provider);
            let keys = Ticketer::new().unwrap();
            let issue = renewal::peer(&base, &keys, 600, false);
            let after = renewal::peer(&base, &keys, 600, empty);
            handshakes(
                label,
                &issue,
                Reconnect::Renewal(&after),
                Reference::new(Some(ca), true),
                Candidate::new(Some(ca), true),
            );
        }
    }
    if std::env::args().nth(2).as_deref() == Some("hosts") {
        let mut peer = (**config).clone();
        peer.send_tls13_tickets = 1;
        peer.session_storage = rustls::server::ServerSessionMemoryCache::new(2048);
        let peer = Arc::new(peer);
        for n in [32, 33] {
            handshakes(
                &format!("{name}_hosts_{n}"),
                &peer,
                Reconnect::Rotate(n),
                Reference::new(Some(ca), true),
                Candidate::new(Some(ca), true),
            );
        }
    }
    if name == "tls13" && std::env::args().nth(2).as_deref() == Some("hints") {
        use rustls::crypto::aws_lc_rs::kx_group::*;
        for (label, group, mode) in [
            ("hint_x25519", X25519, Reconnect::RetryOnce),
            ("hint_p256", SECP256R1, Reconnect::RetryOnce),
            ("hint_hybrid", X25519MLKEM768, Reconnect::Full),
            ("hint_p384", SECP384R1, Reconnect::Full),
        ] {
            // Keep the host cache enabled while the server issues no tickets.
            handshakes(
                label,
                &hints::peer(group, 0),
                mode,
                Reference::new(Some(ca), true),
                Candidate::new(Some(ca), true),
            );
        }
    }
    if name == "tls13" && std::env::args().nth(2).as_deref() == Some("tickets") {
        for (label, count, stateless) in [
            ("ticket_single", 1, false),
            ("ticket_burst", 12, false),
            ("ticket_stateless", 4, true),
        ] {
            let mut peer = (**config).clone();
            peer.send_tls13_tickets = count;
            if stateless {
                peer.ticketer = rustls::crypto::aws_lc_rs::Ticketer::new().unwrap();
            } else {
                // Both adapters share the server. Keep their unconsumed
                // tickets available even during a 32-connection heap batch.
                peer.session_storage = rustls::server::ServerSessionMemoryCache::new(2048);
            }
            handshakes(
                label,
                &Arc::new(peer),
                Reconnect::Resume,
                Reference::new(Some(ca), true),
                Candidate::new(Some(ca), true),
            );
        }
    }
    if std::env::args().nth(2).as_deref() == Some("rejections") {
        rejected(&format!("{name}_bad_tag"), ca, config, None);
    }
    if std::env::args().nth(2).as_deref() == Some("post") {
        use rustls::AlertDescription::{DecodeError, UnexpectedMessage};
        let cfg = flight::protected_peer(name == "tls12", flight::Cipher::Aes128);
        let (head, tail) = post::FINISHED.split_at(1);
        for (case, records, expected) in [
            ("finished", &[post::FINISHED][..], UnexpectedMessage),
            ("short", &[post::SHORT][..], DecodeError),
            ("split", &[head, tail][..], UnexpectedMessage),
        ] {
            rejected(
                &format!("{name}_post_{case}"),
                ca,
                &cfg,
                Some((records, expected)),
            );
        }
    }
    if std::env::args().nth(2).as_deref() == Some("writes") {
        writes::measure(name, ca, config);
        empty_io::measure(name, ca, config);
        duplex::measure(name, ca, config);
        failed::measure(name, ca, config);
        coalesced::measure(name, ca, config);
        records::<16385>(&format!("{name}_16385"), ca, config, 0);
        records::<65536>(&format!("{name}_65536"), ca, config, 0);
        records::<65537>(&format!("{name}_65537"), ca, config, 0);
        if name == "tls13" {
            records::<65536>("update_1_65536", ca, config, 1);
        }
    }
    if name == "tls13" && std::env::args().nth(2).as_deref() == Some("updates") {
        // The warmup leaves a notification pending. Every measured ping
        // sends that reply and receives a fresh request with the echo.
        records::<64>("update_1_64", ca, config, 1);
        records::<16384>("update_1_16384", ca, config, 1);
        records::<64>("update_4_64", ca, config, 4);
    }
}

#[path = "applications.rs"]
mod applications;
