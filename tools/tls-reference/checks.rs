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

fn exchange<S: Send, C>(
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

fn head(stream: &mut impl Read) -> String {
    let mut bytes = Vec::new();
    while !bytes.ends_with(b"\r\n\r\n") {
        assert!(bytes.len() < 8192);
        let mut byte = [0];
        stream.read_exact(&mut byte).unwrap();
        bytes.push(byte[0]);
    }
    String::from_utf8(bytes).unwrap()
}

fn reply(stream: &mut impl Write, bytes: &[u8]) {
    stream.write_all(bytes).unwrap();
    stream.flush().unwrap();
}

fn failure(error: io::Error) -> (io::ErrorKind, String) {
    (error.kind(), error.to_string())
}

fn rejection<C: Client>(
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

pub fn exercise<C: Client>(ca: &[u8], server: &Arc<ServerConfig>) -> Observations {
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
            let request = head(&mut s);
            assert!(request.starts_with("GET /socket?mode=1 HTTP/1.1\r\n"));
            let nonce = request
                .lines()
                .find_map(|line| line.strip_prefix("Sec-WebSocket-Key: "))
                .unwrap();
            let key = websocket::accept_key(nonce.as_bytes().try_into().unwrap());
            let response = format!(
                "HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Accept: {}\r\n\r\n",
                str::from_utf8(&key).unwrap()
            );
            reply(
                &mut s,
                &[response.as_bytes(), b"\x81\x02ok\x88\x00"].concat(),
            );
            // The WebSocket client replies to the close frame.
            let mut close = [0; 6];
            s.read_exact(&mut close).unwrap();
            assert_eq!(close[..2], [0x88, 0x80]);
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

fn agent(ca: &[u8]) -> HttpAgent {
    HttpAgent::config_builder()
        .tls_config(Reference::new(Some(ca), true).0)
        .timeout_global(Some(LIMIT))
        .build()
}

pub fn proxy_child(ca: &[u8]) {
    let response = agent(ca).get("https://localhost/tunnel").call().unwrap();
    assert_eq!(response.into_body().read_to_vec().unwrap(), b"ok");
}

pub fn production(ca: &[u8], server: &Arc<ServerConfig>) {
    exchange(
        |tcp| {
            let mut s = tls(tcp, server);
            for _ in 0..2 {
                assert!(head(&mut s).starts_with("GET /reuse HTTP/1.1\r\n"));
                reply(&mut s, b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\nok");
            }
        },
        |addr| {
            let client = agent(ca);
            for _ in 0..2 {
                let res = client.get(format!("https://{addr}/reuse")).call().unwrap();
                assert_eq!(res.into_body().read_to_vec().unwrap(), b"ok");
            }
        },
    );
    // Limit proxy environment changes to this subprocess.
    exchange(
        |tcp| tunnel(tcp, server),
        |addr| {
            assert!(
                std::process::Command::new(std::env::current_exe().unwrap())
                    .arg("proxy-child")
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
            let result = websocket::client("wss://localhost/socket", dial(addr), Limits::default());
            assert!(
                matches!(result, Err(websocket::Error::Io(e)) if e.kind() == io::ErrorKind::InvalidData)
            );
        },
    );
}
