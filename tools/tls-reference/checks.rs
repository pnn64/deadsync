use super::*;
use deadlib_net::{
    HttpAgent,
    websocket::{self, Limits, Message, WebSocket},
};
use rustls::{CipherSuite, HandshakeKind, ProtocolVersion};
use std::{io, thread};

#[derive(Debug, PartialEq)]
pub struct Observations {
    pub protocol: ProtocolVersion,
    suite: CipherSuite,
    wrong_name: (io::ErrorKind, String),
    unknown_ca: (io::ErrorKind, String),
    truncated: (io::ErrorKind, String),
    timeout: (io::ErrorKind, String),
}

// The native fault injection lives in deadlib-net's unit tests. Verify
// the expected timing, error kind and message against the pinned provider.
pub(super) fn entropy_failures() {
    use rustls::crypto::{GetRandomFailed, SecureRandom, aws_lc_rs::default_provider};
    use std::cell::Cell;
    thread_local! {
        static REMAINING: Cell<usize> = const { Cell::new(0) };
    }
    #[derive(Debug)]
    struct Random;
    impl SecureRandom for Random {
        fn fill(&self, out: &mut [u8]) -> Result<(), GetRandomFailed> {
            REMAINING.set(REMAINING.get().checked_sub(1).ok_or(GetRandomFailed)?);
            default_provider().secure_random.fill(out)
        }
    }
    struct Unused;
    impl Read for Unused {
        fn read(&mut self, _: &mut [u8]) -> io::Result<usize> {
            panic!("unexpected read")
        }
    }
    impl Write for Unused {
        fn write(&mut self, _: &[u8]) -> io::Result<usize> {
            panic!("unexpected write")
        }
        fn flush(&mut self) -> io::Result<()> {
            panic!("unexpected flush")
        }
    }

    let mut provider = default_provider();
    provider.secure_random = &Random;
    let config = rustls::ClientConfig::builder_with_provider(Arc::new(provider))
        .with_safe_default_protocol_versions()
        .unwrap()
        .with_root_certificates(roots::store())
        .with_no_client_auth();
    let client = Reference(Arc::new(config));
    // Compatibility session ID, extension ordering and ClientHello random.
    for draw in 0..3 {
        REMAINING.set(draw);
        let err = client.open("localhost", Unused).err().unwrap();
        assert_eq!(err.kind(), io::ErrorKind::Other);
        assert_eq!(err.to_string(), "failed to get random bytes");
        assert_eq!(REMAINING.get(), 0);
    }
    REMAINING.set(3);
    drop(client.open("localhost", Unused).unwrap());
    assert_eq!(REMAINING.get(), 0);
    eprintln!("3 Rustls entropy failure checks passed");
}

// Creating or dropping an unused connection must not touch the socket.
// The first read, write or explicit flush drives negotiation.
pub(super) fn first_io(client: &impl Client) {
    use std::cell::Cell;
    #[derive(Default)]
    struct Probe {
        reads: Cell<usize>,
        writes: Cell<usize>,
        flushes: Cell<usize>,
    }
    impl Read for &Probe {
        fn read(&mut self, _: &mut [u8]) -> io::Result<usize> {
            self.reads.set(self.reads.get() + 1);
            Err(io::ErrorKind::ConnectionReset.into())
        }
    }
    impl Write for &Probe {
        fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
            assert_eq!(bytes.first(), Some(&22));
            self.writes.set(self.writes.get() + 1);
            Ok(bytes.len())
        }
        fn flush(&mut self) -> io::Result<()> {
            self.flushes.set(self.flushes.get() + 1);
            Ok(())
        }
    }
    for action in [
        "drop",
        "read",
        "write",
        "flush",
        "empty read",
        "empty write",
    ] {
        let p = Probe::default();
        let counts = || (p.writes.get(), p.flushes.get(), p.reads.get());
        let mut s = client.open("localhost", &p).unwrap();
        assert_eq!(counts(), (0, 0, 0));
        if action == "drop" {
            drop(s);
            assert_eq!(counts(), (0, 0, 0));
            continue;
        }
        let err = match action {
            "read" => s.read(&mut [0]).unwrap_err(),
            "empty read" => s.read(&mut []).unwrap_err(),
            "write" => s.write(b"p").unwrap_err(),
            "flush" => s.flush().unwrap_err(),
            _ => s.write(&[]).unwrap_err(),
        };
        assert_eq!(err.kind(), io::ErrorKind::ConnectionReset);
        assert_eq!(counts(), (1, 1, 1), "{action}");
    }
    let p = Probe::default();
    assert!(client.open("bad name", &p).is_err());
    assert_eq!((p.writes.get(), p.flushes.get(), p.reads.get()), (0, 0, 0));
}

pub(super) fn exchange<S: Send, C>(
    peer: impl FnOnce(TcpStream) -> S + Send,
    client: impl FnOnce(SocketAddr) -> C,
) -> (S, C) {
    let (listener, addr) = listen();
    thread::scope(|scope| {
        let server = scope.spawn(|| peer(socket(listener.accept().unwrap().0)));
        let result = client(addr);
        (server.join().unwrap(), result)
    })
}

pub(super) fn head(stream: &mut impl Read) -> String {
    let mut bytes = Vec::new();
    while !bytes.ends_with(b"\r\n\r\n") {
        assert!(bytes.len() < 8192);
        let mut byte = [0];
        stream.read_exact(&mut byte).unwrap();
        bytes.push(byte[0]);
    }
    String::from_utf8(bytes).unwrap()
}

pub(super) fn reply(stream: &mut impl Write, bytes: &[u8]) {
    stream.write_all(bytes).unwrap();
    stream.flush().unwrap();
}

fn failure(error: io::Error) -> (io::ErrorKind, String) {
    (error.kind(), error.to_string())
}

pub(super) fn rejection<C: Client>(
    client: &C,
    server: &Arc<ServerConfig>,
    name: &str,
) -> (io::ErrorKind, String) {
    exchange(
        |tcp| {
            let mut s = tls(tcp, server);
            // No application bytes may reach the peer on a rejected chain.
            assert!(s.read(&mut [0]).is_err());
        },
        |addr| {
            let result = client.open(name, dial(addr)).and_then(|mut s| {
                s.write_all(b"x")?;
                s.flush()
            });
            let e = result.unwrap_err();
            assert_eq!(e.kind(), io::ErrorKind::InvalidData);
            failure(e)
        },
    )
    .1
}

// Pause before the first byte, inside the header and inside ServerHello.
// A successful exchange also checks that no second ClientHello was sent.
pub(super) fn paused_client(client: &impl Client, addr: SocketAddr, remaining: usize) {
    struct Pausing {
        tcp: TcpStream,
        remaining: usize,
        pauses: u8,
    }
    impl Write for Pausing {
        fn write(&mut self, data: &[u8]) -> io::Result<usize> {
            self.tcp.write(data)
        }
        fn flush(&mut self) -> io::Result<()> {
            self.tcp.flush()
        }
    }
    impl Read for Pausing {
        fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
            if self.pauses == 0 {
                return self.tcp.read(out);
            }
            if self.remaining == 0 {
                self.pauses -= 1;
                return Err(if self.pauses == 1 {
                    io::ErrorKind::WouldBlock
                } else {
                    io::ErrorKind::TimedOut
                }
                .into());
            }
            let n = self.remaining.min(out.len());
            let got = self.tcp.read(&mut out[..n])?;
            self.remaining -= got;
            Ok(got)
        }
    }
    let tcp = Pausing {
        tcp: dial(addr),
        remaining,
        pauses: 2,
    };
    let mut s = client.open("localhost", tcp).unwrap();
    if remaining == 0 {
        assert_eq!(s.flush().unwrap_err().kind(), io::ErrorKind::WouldBlock);
    } else {
        s.flush().unwrap();
    }
    assert_eq!(s.write(b"p").unwrap_err().kind(), io::ErrorKind::TimedOut);
    reply(&mut s, b"p");
    let mut byte = [0];
    s.read_exact(&mut byte).unwrap();
    assert_eq!(byte, *b"r");
}
pub(super) fn paused_hello(client: &impl Client, server: &Arc<ServerConfig>) {
    for remaining in [0, 3, 12] {
        exchange(
            |tcp| {
                let mut s = tls(tcp, server);
                let mut byte = [0];
                s.read_exact(&mut byte).unwrap();
                assert_eq!(byte, *b"p");
                reply(&mut s, b"r");
            },
            |addr| {
                paused_client(client, addr, remaining);
            },
        );
    }
}

// Target byte offsets rather than write counts. Rustls can send CCS separately
// from the second ClientHello, while the native client coalesces them.
#[derive(Clone, Copy, Debug)]
pub(super) enum Stop {
    Write(usize, io::ErrorKind, u8),
    Zero(usize, u8),
    Flush(io::ErrorKind),
    Read(usize),
    BlockedWrite(usize),
}

struct Stalled {
    tcp: TcpStream,
    stop: Option<Stop>,
    retry: bool,
    received: bool,
    retry_sent: bool,
    timeout_on_poll: bool,
}

impl Write for Stalled {
    fn write(&mut self, data: &[u8]) -> io::Result<usize> {
        if self.received == self.retry
            && let Some(stop @ (Stop::Write(..) | Stop::Zero(..))) = &mut self.stop
        {
            let (left, count, result) = match stop {
                Stop::Write(left, kind, count) => (left, count, Err((*kind).into())),
                Stop::Zero(left, count) => (left, count, Ok(0)),
                _ => unreachable!(),
            };
            if *left != 0 {
                let n = self.tcp.write(&data[..data.len().min(*left)])?;
                *left -= n;
                return Ok(n);
            }
            *count -= 1;
            if *count == 0 {
                self.stop = None;
            }
            return result;
        }
        let n = self.tcp.write(data)?;
        if self.received {
            self.retry_sent = true;
        }
        Ok(n)
    }
    fn flush(&mut self) -> io::Result<()> {
        if self.received == self.retry
            && let Some(Stop::Flush(kind)) = self.stop
        {
            self.stop = None;
            return Err(kind.into());
        }
        self.tcp.flush()
    }
}
impl Read for Stalled {
    fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
        if self.timeout_on_poll && self.stop.is_none() {
            self.timeout_on_poll = false;
            return Err(io::ErrorKind::TimedOut.into());
        }
        if self.retry_sent
            && let Some(Stop::Read(left)) = &mut self.stop
        {
            if *left == 0 {
                self.stop = None;
                return Err(io::ErrorKind::TimedOut.into());
            }
            let n = out.len().min(*left);
            let got = self.tcp.read(&mut out[..n])?;
            *left -= got;
            return Ok(got);
        }
        let n = self.tcp.read(out)?;
        self.received |= n != 0;
        Ok(n)
    }
}

pub(super) fn stalled_client(client: &impl Client, addr: SocketAddr, retry: bool, stop: Stop) {
    use io::ErrorKind::{TimedOut, WouldBlock};
    let mut io = Stalled {
        tcp: dial(addr),
        stop: Some(match stop {
            Stop::BlockedWrite(n) => Stop::Write(n, WouldBlock, 2),
            other => other,
        }),
        timeout_on_poll: matches!(stop, Stop::BlockedWrite(_)),
        retry,
        received: false,
        retry_sent: false,
    };
    let mut s = client.open("localhost", &mut io).unwrap();
    let (kind, failures) = match stop {
        Stop::Write(n, kind, count) => (
            kind,
            count - u8::from(kind == WouldBlock && (retry || n != 0)),
        ),
        Stop::Zero(_, count) => (io::ErrorKind::WriteZero, count / 3),
        Stop::Flush(kind) => (kind, 1),
        Stop::Read(_) | Stop::BlockedWrite(_) => (TimedOut, 1),
    };
    for _ in 0..failures {
        assert_eq!(
            s.flush().unwrap_err().kind(),
            kind,
            "{stop:?} retry={retry}"
        );
    }
    s.flush().unwrap();
    reply(&mut s, b"p");
    let mut b = [0];
    s.read_exact(&mut b).unwrap();
    assert_eq!(b, *b"r");
    drop(s);
    assert!(
        io.stop.is_none() && !io.timeout_on_poll,
        "missed {stop:?} retry={retry}"
    );
}

// Both writes may be accepted before ClientHello is complete. A subsequent
// flush must deliver them once, in order, even after reporting WriteZero.
fn buffered_hello(client: &impl Client, config: &Arc<ServerConfig>, retry: bool, zeros: u8) {
    exchange(
        |tcp| {
            let mut s = tls(tcp, config);
            let mut bytes = [0; 3];
            s.read_exact(&mut bytes).unwrap();
            assert_eq!(bytes, *b"pqr");
            assert_eq!(
                s.conn.handshake_kind(),
                Some(if retry {
                    HandshakeKind::FullWithHelloRetryRequest
                } else {
                    HandshakeKind::Full
                })
            );
            reply(&mut s, b"s");
        },
        |addr| {
            let mut io = Stalled {
                tcp: dial(addr),
                stop: Some(Stop::Zero(12, zeros)),
                timeout_on_poll: false,
                retry,
                received: false,
                retry_sent: false,
            };
            let mut s = client.open("localhost", &mut io).unwrap();
            assert_eq!(s.write(b"p").unwrap(), 1);
            assert_eq!(s.write(b"q").unwrap(), 1);
            if zeros == 9 {
                assert_eq!(s.flush().unwrap_err().kind(), io::ErrorKind::WriteZero);
            }
            s.flush().unwrap();
            reply(&mut s, b"r");
            let mut b = [0];
            s.read_exact(&mut b).unwrap();
            assert_eq!(b, *b"s");
            drop(s);
            assert!(io.stop.is_none());
        },
    );
}

pub(super) fn interrupted_hellos(ca: &'static [u8], config: &Arc<ServerConfig>, retry: bool) {
    use io::ErrorKind::{Interrupted, TimedOut, WouldBlock};
    let old = Reference::new(Some(ca), false);
    let new = Candidate::new(Some(ca), false);
    let mut cases = vec![
        Stop::Flush(WouldBlock),
        Stop::Flush(TimedOut),
        Stop::Flush(Interrupted),
        Stop::Flush(io::ErrorKind::BrokenPipe),
    ];
    for n in [0, 3, 6, 12, 100] {
        cases.extend([
            Stop::Write(n, WouldBlock, 1),
            Stop::Write(n, WouldBlock, 2),
            Stop::Write(n, TimedOut, 2),
            Stop::Write(n, Interrupted, 1),
            Stop::Write(n, io::ErrorKind::BrokenPipe, 2),
            Stop::Write(n, io::ErrorKind::WriteZero, 1),
            Stop::Zero(n, 1),
            Stop::Zero(n, 2),
            Stop::Zero(n, 3),
            Stop::Zero(n, 5),
        ]);
    }
    if retry {
        cases.extend([Stop::Read(0), Stop::Read(3), Stop::Read(12)]);
    }
    for &stop in &cases {
        for local in [false, true] {
            exchange(
                |tcp| {
                    let mut s = tls(tcp, config);
                    let mut byte = [0];
                    s.read_exact(&mut byte).unwrap();
                    assert_eq!(
                        s.conn.handshake_kind(),
                        Some(if retry {
                            HandshakeKind::FullWithHelloRetryRequest
                        } else {
                            HandshakeKind::Full
                        })
                    );
                    assert_eq!(byte, *b"p");
                    reply(&mut s, b"r");
                },
                |addr| {
                    if local {
                        stalled_client(&new, addr, retry, stop)
                    } else {
                        stalled_client(&old, addr, retry, stop)
                    }
                },
            );
        }
    }
    for zeros in [2, 3, 5, 6, 9] {
        buffered_hello(&old, config, retry, zeros);
        buffered_hello(&new, config, retry, zeros);
    }
    eprintln!("5 buffered hello comparisons passed, retry={retry}");
    eprintln!(
        "{} interrupted hello comparisons passed, retry={retry}",
        cases.len()
    );
}

// Lobby sockets switch to nonblocking reads after the upgrade. Twitch
// uses a polling timeout. Neither condition should lose the next message.
fn polling<C: Client>(client: &C, server: &Arc<ServerConfig>) -> (io::ErrorKind, String) {
    let (release, wait) = std::sync::mpsc::channel();
    exchange(
        move |tcp| {
            let mut s = tls(tcp, server);
            s.read_exact(&mut [0]).unwrap();
            reply(&mut s, b"a");
            wait.recv_timeout(LIMIT).unwrap();
            reply(&mut s, b"b");
        },
        |addr| {
            let tcp = dial(addr);
            // Change the exact socket used by TLS, as the application does.
            let settings = &tcp;
            let mut s = client.open("localhost", &tcp).unwrap();
            reply(&mut s, b"x");
            let mut byte = [0];
            s.read_exact(&mut byte).unwrap();
            assert_eq!(byte, *b"a");
            settings.set_nonblocking(true).unwrap();
            assert_eq!(
                s.read(&mut byte).unwrap_err().kind(),
                io::ErrorKind::WouldBlock
            );
            settings.set_nonblocking(false).unwrap();
            settings
                .set_read_timeout(Some(Duration::from_millis(50)))
                .unwrap();
            let timeout = s.read(&mut byte).unwrap_err();
            assert!(matches!(
                timeout.kind(),
                io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut
            ));
            settings.set_read_timeout(Some(LIMIT)).unwrap();
            release.send(()).unwrap();
            s.read_exact(&mut byte).unwrap();
            assert_eq!(byte, *b"b");
            failure(timeout)
        },
    )
    .1
}

pub fn exercise<C: Client>(ca: &'static [u8], server: &Arc<ServerConfig>) -> Observations {
    let client = C::new(Some(ca), true);
    let mut session = None;
    for kind in [HandshakeKind::Full, HandshakeKind::Resumed] {
        let (negotiated, ()) = exchange(
            |tcp| {
                let mut s = tls(tcp, server);
                let mut body = [0; 32769];
                s.read_exact(&mut body).unwrap();
                assert_eq!(body, [0x5a; 32769]);
                assert_eq!(s.conn.server_name(), Some("localhost"));
                assert_eq!(s.conn.handshake_kind(), Some(kind));
                assert!(s.conn.alpn_protocol().is_none());
                for part in body.chunks(953) {
                    reply(&mut s, part);
                }
                s.conn.send_close_notify();
                s.flush().unwrap();
                (
                    s.conn.protocol_version().unwrap(),
                    s.conn.negotiated_cipher_suite().unwrap().suite(),
                )
            },
            |addr| {
                let mut s = client.open("localhost", dial(addr)).unwrap();
                reply(&mut s, &[0x5a; 32769]);
                let mut body = Vec::new();
                s.read_to_end(&mut body).unwrap();
                assert_eq!(body, [0x5a; 32769]);
            },
        );
        if let Some(first) = session {
            assert_eq!(first, negotiated);
        }
        session = Some(negotiated);
    }
    let (protocol, suite) = session.unwrap();
    let wrong_name = rejection(&client, server, "not-localhost.invalid");
    let unknown_ca = rejection(&C::new(None, false), server, "localhost");
    let (_, truncated) = exchange(
        |tcp| {
            let mut s = tls(tcp, server);
            s.read_exact(&mut [0]).unwrap();
            assert!(s.conn.server_name().is_none());
            reply(&mut s, b"partial");
            // Close TCP without TLS close_notify.
        },
        |addr| {
            let mut s = client.open("127.0.0.1", dial(addr)).unwrap();
            reply(&mut s, b"x");
            let mut bytes = Vec::new();
            let e = s.read_to_end(&mut bytes).unwrap_err();
            assert_eq!(e.kind(), io::ErrorKind::UnexpectedEof);
            assert_eq!(bytes, b"partial");
            failure(e)
        },
    );

    exchange(
        |tcp| {
            let mut s = tls(tcp, server);
            websocket_peer(&mut s);
        },
        |addr| {
            let s = client.open("localhost", dial(addr)).unwrap();
            let mut ws =
                WebSocket::client(s, "localhost", "/socket?mode=1", Limits::default()).unwrap();
            assert_eq!(ws.read().unwrap(), Message::Text("ok"));
            assert_eq!(ws.read().unwrap(), Message::Close(None));
            ws.flush().unwrap();
        },
    );
    exchange(
        |tcp| tunnel(tcp, server),
        |addr| {
            let mut outer = client.open("127.0.0.1", dial(addr)).unwrap();
            reply(
                &mut outer,
                b"CONNECT localhost:443 HTTP/1.1\r\nHost: localhost:443\r\n\r\n",
            );
            assert!(head(&mut outer).starts_with("HTTP/1.1 200 "));
            let mut inner = client.open("localhost", outer).unwrap();
            reply(
                &mut inner,
                b"GET /tunnel HTTP/1.1\r\nHost: localhost\r\n\r\n",
            );
            assert!(head(&mut inner).starts_with("HTTP/1.1 200 "));
            let mut bytes = [0; 2];
            inner.read_exact(&mut bytes).unwrap();
            assert_eq!(&bytes, b"ok");
        },
    );
    Observations {
        protocol,
        suite,
        wrong_name,
        unknown_ca,
        truncated,
        timeout: polling(&client, server),
    }
}

fn tunnel(tcp: TcpStream, server: &Arc<ServerConfig>) {
    let mut outer = tls(tcp, server);
    assert!(head(&mut outer).starts_with("CONNECT localhost:443 HTTP/1.1\r\n"));
    reply(&mut outer, b"HTTP/1.1 200 Connection established\r\n\r\n");
    let mut inner = tls(outer, server);
    assert!(head(&mut inner).starts_with("GET /tunnel HTTP/1.1\r\n"));
    assert_eq!(inner.conn.server_name(), Some("localhost"));
    reply(
        &mut inner,
        b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\nok",
    );
}

pub(super) fn upgrade_response(s: &mut impl Read) -> String {
    let request = head(s);
    assert!(request.starts_with("GET /socket?mode=1 HTTP/1.1\r\n"));
    let nonce = request
        .lines()
        .find_map(|line| line.strip_prefix("Sec-WebSocket-Key: "))
        .unwrap();
    let key = websocket::accept_key(nonce.as_bytes().try_into().unwrap());
    format!(
        "HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Accept: {}\r\n\r\n",
        str::from_utf8(&key).unwrap()
    )
}

fn websocket_peer(s: &mut (impl Read + Write)) {
    let response = upgrade_response(s);
    reply(s, &[response.as_bytes(), b"\x81\x02ok\x88\x00"].concat());
    // The WebSocket client replies to the close frame.
    let mut close = [0; 6];
    s.read_exact(&mut close).unwrap();
    assert_eq!(close[..2], [0x88, 0x80]);
}

pub(super) fn reference_config(ca: &[u8]) -> Arc<reference_net::TlsClientConfig> {
    Arc::new(
        reference_net::TlsConfigBuilder::default()
            .add_root_certificate(ca)
            .unwrap()
            .build(),
    )
}

pub(super) fn agent(ca: &'static [u8], local: bool) -> impl Fn(&str) -> Vec<u8> {
    let native = local.then(|| {
        HttpAgent::config_builder()
            .tls_config(Candidate::new(Some(ca), true).0)
            .timeout_global(Some(LIMIT))
            .build()
    });
    let reference = (!local).then(|| {
        reference_net::HttpAgent::config_builder()
            .tls_config(reference_config(ca))
            .timeout_global(Some(LIMIT))
            .build()
    });
    move |url| {
        if let Some(client) = &native {
            client
                .get(url)
                .call()
                .unwrap()
                .into_body()
                .read_to_vec()
                .unwrap()
        } else {
            reference
                .as_ref()
                .unwrap()
                .get(url)
                .call()
                .unwrap()
                .into_body()
                .read_to_vec()
                .unwrap()
        }
    }
}

// A different application protocol on a fresh TCP connection must still
// see the shared session cache.
pub(super) fn shared(ca: &[u8], peer: &Arc<ServerConfig>) {
    use rustls::HandshakeKind::{Full, Resumed};
    let mut server = (**peer).clone();
    server.alpn_protocols = vec![b"http/1.1".to_vec()];
    let server = Arc::new(server);
    for sni in [false, true] {
        for resume in [false, true] {
            let config = {
                let roots = [ca.to_vec()];
                let protocol = b"http/1.1".to_vec();
                Arc::new(
                    deadlib_net::TlsConfigBuilder::default()
                        .with_root_certificates(roots)
                        .unwrap()
                        .alpn_protocols(&[&protocol])
                        .unwrap()
                        .enable_sni(sni)
                        .resumption(resume)
                        .build(),
                )
            };
            let check = |conn: &rustls::ServerConnection, kind| {
                assert_eq!(conn.server_name(), sni.then_some("localhost"));
                assert_eq!(conn.alpn_protocol(), Some(&b"http/1.1"[..]));
                assert_eq!(conn.handshake_kind(), Some(kind));
            };
            exchange(
                |tcp| {
                    let mut s = tls(tcp, &server);
                    assert!(head(&mut s).starts_with("GET /shared HTTP/1.1\r\n"));
                    check(&s.conn, Full);
                    reply(
                        &mut s,
                        b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\nok",
                    );
                },
                |addr| {
                    let agent = HttpAgent::config_builder()
                        .tls_config(config.clone())
                        .timeout_global(Some(LIMIT))
                        .build();
                    let response = agent
                        .get(format!("https://localhost:{}/shared", addr.port()))
                        .call()
                        .unwrap();
                    assert_eq!(response.into_body().read_to_vec().unwrap(), b"ok");
                },
            );
            exchange(
                |tcp| {
                    let mut s = tls(tcp, &server);
                    websocket_peer(&mut s);
                    check(&s.conn, if resume { Resumed } else { Full });
                },
                |addr| {
                    let mut ws = websocket::client_with_tls_config(
                        "wss://localhost/socket?mode=1",
                        dial(addr),
                        Limits::default(),
                        config,
                    )
                    .unwrap();
                    assert_eq!(ws.read().unwrap(), Message::Text("ok"));
                    assert_eq!(ws.read().unwrap(), Message::Close(None));
                    ws.flush().unwrap();
                },
            );
        }
    }
    // Replacement must discard previously added roots, including the test CA.
    let empty = Arc::new(
        deadlib_net::TlsConfigBuilder::default()
            .add_root_certificate(ca)
            .unwrap()
            .with_root_certificates(std::iter::empty::<&[u8]>())
            .unwrap()
            .build(),
    );
    exchange(
        |tcp| assert!(tls(tcp, peer).read(&mut [0]).is_err()),
        |addr| {
            let result = websocket::client_with_tls_config(
                "wss://localhost/socket",
                dial(addr),
                Limits::default(),
                empty,
            );
            assert!(
                matches!(result,Err(websocket::Error::Io(e)) if e.kind()==io::ErrorKind::InvalidData && e.to_string().contains("UnknownIssuer"))
            );
        },
    );
    eprintln!("5 shared HTTPS/WSS configuration checks passed");
}

pub fn proxy_child(ca: &'static [u8]) {
    let get = agent(ca, std::env::args().nth(2).as_deref() == Some("local"));
    assert_eq!(get("https://localhost/tunnel"), b"ok");
}

pub fn production(ca: &'static [u8], server: &Arc<ServerConfig>, local: bool) {
    exchange(
        |tcp| {
            let mut s = tls(tcp, server);
            for _ in 0..2 {
                assert!(head(&mut s).starts_with("GET /reuse HTTP/1.1\r\n"));
                reply(&mut s, b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\nok");
            }
        },
        |addr| {
            let client = agent(ca, local);
            for _ in 0..2 {
                assert_eq!(client(&format!("https://{addr}/reuse")), b"ok");
            }
        },
    );
    if local {
        exchange(
            |tcp| websocket_peer(&mut tls(tcp, server)),
            |addr| {
                let mut ws = websocket::client_with_tls_config(
                    "wss://localhost/socket?mode=1",
                    dial(addr),
                    Limits::default(),
                    Candidate::new(Some(ca), true).0,
                )
                .unwrap();
                assert_eq!(ws.get_ref().tcp().peer_addr().unwrap(), addr);
                assert_eq!(ws.read().unwrap(), Message::Text("ok"));
                assert_eq!(ws.read().unwrap(), Message::Close(None));
                ws.flush().unwrap();
            },
        );
    }
    // Limit proxy environment changes to this subprocess.
    exchange(
        |tcp| tunnel(tcp, server),
        |addr| {
            assert!(
                std::process::Command::new(std::env::current_exe().unwrap())
                    .arg("proxy-child")
                    .arg(if local { "local" } else { "reference" })
                    .env("ALL_PROXY", format!("https://{addr}"))
                    .status()
                    .unwrap()
                    .success()
            );
        },
    );
    exchange(
        |tcp| assert!(tls(tcp, server).read(&mut [0]).is_err()),
        |addr| {
            let url = "wss://localhost/socket";
            let err = if local {
                websocket::client(url, dial(addr), Limits::default()).err()
            } else {
                reference_net::websocket::client(url, dial(addr), Limits::default()).err()
            };
            assert!(
                matches!(err, Some(websocket::Error::Io(e)) if e.kind() == io::ErrorKind::InvalidData)
            );
        },
    );
}
