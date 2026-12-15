//! Compare complete TLS 1.2 and 1.3 client work on loopback. Server runs on another thread.
#![allow(clippy::duplicate_mod)]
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

#[allow(dead_code)]
#[path = "../../crates/deadlib-net/src/tls/hello/mod.rs"]
mod hello;

#[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
#[macro_use]
#[path = "record_cpu.rs"]
mod cpu;
#[allow(dead_code)]
mod local;
#[allow(dead_code)]
mod peer;
#[allow(dead_code)]
mod test_server;
use local::{client::Client, x509::Anchor};
use rustls::{
    ClientConfig, ClientConnection, HandshakeKind, RootCertStore, StreamOwned,
    SupportedCipherSuite,
    crypto::aws_lc_rs::{cipher_suite::*, default_provider},
};
use std::{
    io::{Read, Write},
    sync::Arc,
};

fn echo(stream: &mut (impl Read + Write)) {
    stream.write_all(b"proof").unwrap();
    stream.flush().unwrap();
    let mut reply = [0; 5];
    stream.read_exact(&mut reply).unwrap();
    assert_eq!(&reply, b"proof");
}

fn exercise(name: &str, suite: SupportedCipherSuite, resume: bool) {
    let mut provider = default_provider();
    provider.cipher_suites = vec![suite];
    let folder = name.split_once('_').map(|(auth, _)| auth);
    let dir = std::path::Path::new(folder.unwrap_or("."));
    let server = Arc::new(test_server::server_from(provider, folder.is_some(), dir));
    let ca = std::fs::read(dir.join("ca.der")).unwrap();
    let anchors = [Anchor::from_der(&ca).unwrap()];
    let client = Client::new("localhost", &anchors, &[b"http/1.1"], resume);
    let mut store = RootCertStore::empty();
    store.add(ca.clone().into()).unwrap();
    let mut config = ClientConfig::builder_with_provider(Arc::new(default_provider()))
        .with_safe_default_protocol_versions()
        .unwrap()
        .with_root_certificates(store)
        .with_no_client_auth();
    if !resume {
        config.resumption = rustls::client::Resumption::disabled();
    }
    config.alpn_protocols = server.alpn_protocols.clone();
    let config = Arc::new(config);
    let (listener, addr) = peer::listen();
    let mode = if resume { "resumed" } else { "full" };
    let label = format!("{name}_{mode}");
    std::thread::scope(|scope| {
        scope.spawn(move || {
            for i in 0.. {
                let tcp = peer::socket(listener.accept().unwrap().0);
                if tcp.peek(&mut [0]).unwrap() == 0 {
                    break;
                }
                let mut stream = peer::tls(tcp, &server);
                let mut buf = [0; 5];
                stream.read_exact(&mut buf).unwrap();
                assert_eq!(
                    stream.conn.handshake_kind(),
                    Some(if resume && i >= 2 {
                        HandshakeKind::Resumed
                    } else {
                        HandshakeKind::Full
                    })
                );
                if folder.is_some() && (!resume || i < 2) {
                    assert_eq!(
                        stream.conn.negotiated_key_exchange_group().unwrap().name(),
                        rustls::NamedGroup::secp384r1
                    );
                }
                assert_eq!(stream.conn.alpn_protocol(), Some(&b"http/1.1"[..]));
                stream.write_all(&buf).unwrap();
                stream.flush().unwrap();
            }
        });
        // Wake the accept loop on success and on a failed assertion.
        struct Done(std::net::SocketAddr);
        impl Drop for Done {
            fn drop(&mut self) {
                let _ = std::net::TcpStream::connect(self.0);
            }
        }
        let _done = Done(addr);
        let old = || {
            // HTTP and Twitch both open TCP before creating a TLS connection.
            let tcp = peer::dial(addr);
            let conn =
                ClientConnection::new(config.clone(), "localhost".try_into().unwrap()).unwrap();
            let mut stream = StreamOwned::new(conn, tcp);
            echo(&mut stream);
            assert_eq!(stream.conn.alpn_protocol(), Some(&b"http/1.1"[..]));
            assert_eq!(
                stream.conn.negotiated_cipher_suite().unwrap().suite(),
                suite.suite()
            );
        };
        let new = || {
            let mut stream = client.connect(peer::dial(addr)).unwrap();
            echo(&mut stream);
            assert_eq!(stream.is_tls12(), folder.is_some());
            assert_eq!(stream.alpn(), Some(&b"http/1.1"[..]));
            assert_eq!(stream.suite(), u16::from(suite.suite()));
        };
        old();
        new();
        if std::env::args().nth(1).is_some() {
            #[cfg(any(
                feature = "allocations",
                windows,
                all(
                    target_os = "linux",
                    any(target_arch = "x86_64", target_arch = "x86", target_arch = "aarch64")
                )
            ))]
            counter::compare(&label, 4, old, new);
        } else {
            old();
            new();
        }
    });
    eprintln!("{label} passed");
}

fn legacy_master(port: u16) {
    use std::{
        net::TcpStream,
        time::{Duration, Instant},
    };
    let ca = std::fs::read("ca.der").unwrap();
    let roots = [Anchor::from_der(&ca).unwrap()];
    let client = Client::new("localhost", &roots, &[], true);
    let mut store = RootCertStore::empty();
    store.add(ca.clone().into()).unwrap();
    let config = Arc::new(
        ClientConfig::builder_with_provider(Arc::new(default_provider()))
            .with_safe_default_protocol_versions()
            .unwrap()
            .with_root_certificates(store)
            .with_no_client_auth(),
    );
    let dial = || {
        let start = Instant::now();
        loop {
            match TcpStream::connect((std::net::Ipv4Addr::LOCALHOST, port)) {
                Ok(tcp) => return peer::socket(tcp),
                Err(err)
                    if err.kind() == std::io::ErrorKind::ConnectionRefused
                        && start.elapsed() < peer::LIMIT =>
                {
                    std::thread::sleep(Duration::from_millis(10))
                }
                Err(err) => panic!("OpenSSL connection failed {err}"),
            }
        }
    };
    fn get(stream: &mut (impl Read + Write)) {
        stream.write_all(b"GET / HTTP/1.0\r\n\r\n").unwrap();
        stream.flush().unwrap();
        let mut reply = Vec::new();
        stream.read_to_end(&mut reply).unwrap();
        assert!(reply.starts_with(b"HTTP/1.0 200"));
    }
    for resumed in [false, true] {
        let tcp = dial();
        let conn = ClientConnection::new(config.clone(), "localhost".try_into().unwrap()).unwrap();
        let mut reference = StreamOwned::new(conn, tcp);
        get(&mut reference);
        assert_eq!(
            reference.conn.handshake_kind(),
            Some(if resumed {
                HandshakeKind::Resumed
            } else {
                HandshakeKind::Full
            })
        );
        drop(reference);
        let mut candidate = client.connect(dial()).unwrap();
        get(&mut candidate);
        assert_eq!(candidate.suite(), 0xc02f);
        assert_eq!(candidate.resumed(), resumed);
    }
    eprintln!("reference=rustls candidate=deadlib-net-tls12 legacy master full and resumed passed");
}

fn main() {
    #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
    eprintln!("record CPU profile={}", cpu::PROFILE.name);
    if std::env::var_os("REQUIRE_TLS_CANDIDATE").is_some() {
        std::process::exit(2);
    }
    if std::env::args().nth(1).as_deref() == Some("--legacy-master") {
        legacy_master(std::env::args().nth(2).unwrap().parse().unwrap());
        return;
    }
    if std::path::Path::new("ecdsa/leaf.der").exists() {
        eprintln!("reference=rustls candidate=deadlib-net-tls12");
        for (name, suite) in [
            ("rsa_aes128", TLS_ECDHE_RSA_WITH_AES_128_GCM_SHA256),
            ("rsa_aes256", TLS_ECDHE_RSA_WITH_AES_256_GCM_SHA384),
            ("rsa_chacha20", TLS_ECDHE_RSA_WITH_CHACHA20_POLY1305_SHA256),
            ("ecdsa_aes128", TLS_ECDHE_ECDSA_WITH_AES_128_GCM_SHA256),
            ("ecdsa_aes256", TLS_ECDHE_ECDSA_WITH_AES_256_GCM_SHA384),
            (
                "ecdsa_chacha20",
                TLS_ECDHE_ECDSA_WITH_CHACHA20_POLY1305_SHA256,
            ),
        ] {
            exercise(name, suite, false);
            exercise(name, suite, true);
        }
        return;
    }
    eprintln!("reference=rustls candidate=deadlib-net-tls13");
    for (name, suite) in [
        ("aes128", TLS13_AES_128_GCM_SHA256),
        ("aes256", TLS13_AES_256_GCM_SHA384),
        ("chacha20", TLS13_CHACHA20_POLY1305_SHA256),
    ] {
        exercise(name, suite, false);
        exercise(name, suite, true);
    }
}
