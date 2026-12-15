use rustls::{ServerConfig, ServerConnection, StreamOwned, SupportedProtocolVersion};
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::sync::Arc;
use std::time::Duration;

pub(super) const LIMIT: Duration = Duration::from_secs(5);

pub(super) fn server(version: &'static SupportedProtocolVersion) -> Arc<ServerConfig> {
    server_with_provider(version, rustls::crypto::aws_lc_rs::default_provider())
}

pub(super) fn server_with_provider(
    version: &'static SupportedProtocolVersion,
    provider: rustls::crypto::CryptoProvider,
) -> Arc<ServerConfig> {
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

pub(super) fn tls<S: Read + Write>(
    tcp: S,
    server: &Arc<ServerConfig>,
) -> StreamOwned<ServerConnection, S> {
    StreamOwned::new(ServerConnection::new(server.clone()).unwrap(), tcp)
}

pub(super) fn socket(tcp: TcpStream) -> TcpStream {
    tcp.set_read_timeout(Some(LIMIT)).unwrap();
    tcp.set_write_timeout(Some(LIMIT)).unwrap();
    tcp.set_nodelay(true).unwrap();
    tcp
}

pub(super) fn dial(addr: SocketAddr) -> TcpStream {
    socket(TcpStream::connect_timeout(&addr, LIMIT).unwrap())
}

pub(super) fn listen() -> (TcpListener, SocketAddr) {
    let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
    let addr = listener.local_addr().unwrap();
    (listener, addr)
}
