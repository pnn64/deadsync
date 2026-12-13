//! Run via run.py. All connections go to a local test peer.
mod checks;
mod client;
#[path = "../../crates/deadlib-net/src/http/roots.rs"]
mod roots;

#[cfg(any(windows, all(target_os = "linux", target_arch = "x86_64")))]
mod bench;

use client::{Candidate, Client, Reference};
use rustls::{ServerConfig, ServerConnection, StreamOwned, SupportedProtocolVersion, version};
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::sync::Arc;
use std::time::Duration;

const LIMIT: Duration = Duration::from_secs(5);

fn server(version: &'static SupportedProtocolVersion) -> Arc<ServerConfig> {
    let provider = rustls::crypto::aws_lc_rs::default_provider();
    let config = ServerConfig::builder_with_provider(Arc::new(provider))
        .with_protocol_versions(&[version])
        .unwrap()
        .with_no_client_auth()
        .with_single_cert(
            vec![std::fs::read("leaf.der").unwrap().into()],
            rustls::pki_types::PrivatePkcs8KeyDer::from(std::fs::read("key.der").unwrap()).into(),
        )
        .unwrap();
    Arc::new(config)
}

fn tls<S: Read + Write>(tcp: S, server: &Arc<ServerConfig>) -> StreamOwned<ServerConnection, S> {
    StreamOwned::new(ServerConnection::new(server.clone()).unwrap(), tcp)
}

fn socket(tcp: TcpStream) -> TcpStream {
    tcp.set_read_timeout(Some(LIMIT)).unwrap();
    tcp.set_write_timeout(Some(LIMIT)).unwrap();
    tcp.set_nodelay(true).unwrap();
    tcp
}

fn dial(addr: SocketAddr) -> TcpStream {
    socket(TcpStream::connect_timeout(&addr, LIMIT).unwrap())
}

fn listen() -> (TcpListener, SocketAddr) {
    let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
    let addr = listener.local_addr().unwrap();
    (listener, addr)
}

fn main() {
    let ca = std::fs::read("ca.der").unwrap();
    let mode = std::env::args().nth(1);
    if mode.as_deref() == Some("proxy-child") {
        return checks::proxy_child(&ca);
    }
    let control = std::any::TypeId::of::<Reference>() == std::any::TypeId::of::<Candidate>();
    if control && std::env::var_os("REQUIRE_TLS_CANDIDATE").is_some() {
        eprintln!("Control build. No independent candidate has been installed.");
        std::process::exit(2);
    }
    eprintln!(
        "reference={} candidate={} control={control}",
        std::any::type_name::<Reference>(),
        std::any::type_name::<Candidate>()
    );
    for (name, version) in [("tls12", &version::TLS12), ("tls13", &version::TLS13)] {
        let config = server(version);
        if mode.is_none() {
            let reference = checks::exercise::<Reference>(&ca, &config);
            let candidate = checks::exercise::<Candidate>(&ca, &config);
            assert_eq!(reference, candidate, "{name}");
            assert_eq!(reference.protocol, version.version);
            checks::production(&ca, &config);
            eprintln!("{name} passed {reference:?}");
        } else {
            #[cfg(any(windows, all(target_os = "linux", target_arch = "x86_64")))]
            bench::measure(name, &ca, &config);
            #[cfg(not(any(windows, all(target_os = "linux", target_arch = "x86_64"))))]
            panic!("cycle counter unavailable on this host");
        }
    }
}
