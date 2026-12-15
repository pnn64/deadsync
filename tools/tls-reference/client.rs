use rustls::{ClientConfig, client::Resumption, pki_types::ServerName};
use std::io::{self, Read, Write};
use std::sync::Arc;

/// One instance owns a reusable configuration and its session cache.
/// A transport can itself be encrypted (CONNECT through an HTTPS proxy).
pub trait Client: Sized {
    fn new(test_ca: Option<&'static [u8]>, resume: bool) -> Self;
    fn open<S: Read + Write>(&self, host: &str, transport: S) -> io::Result<impl Read + Write>;
}

pub struct Reference(pub Arc<ClientConfig>);

impl Client for Reference {
    fn new(test_ca: Option<&'static [u8]>, resume: bool) -> Self {
        let mut store = super::roots::store();
        if let Some(ca) = test_ca {
            store.add(ca.into()).unwrap();
        }
        // Match deadlib-net's default provider selection and protocol list.
        #[allow(deprecated)]
        let mut config = ClientConfig::builder()
            .with_root_certificates(store)
            .with_no_client_auth();
        if !resume {
            config.resumption = Resumption::disabled();
        }
        Self(Arc::new(config))
    }

    fn open<S: Read + Write>(&self, host: &str, transport: S) -> io::Result<impl Read + Write> {
        let name = ServerName::try_from(host.to_owned()).map_err(io::Error::other)?;
        let conn = rustls::ClientConnection::new(self.0.clone(), name).map_err(io::Error::other)?;
        Ok(Box::new(rustls::StreamOwned::new(conn, transport)))
    }
}

pub struct Candidate(pub Arc<deadlib_net::Connector>);

impl Client for Candidate {
    fn new(test_ca: Option<&'static [u8]>, resume: bool) -> Self {
        Self(Arc::new(
            deadlib_net::Connector::new(test_ca, resume).unwrap(),
        ))
    }

    fn open<S: Read + Write>(&self, host: &str, transport: S) -> io::Result<impl Read + Write> {
        self.0.open(host, transport)
    }
}

/// Explicit opt-in only. Negotiate with the public service endpoints using
/// the shipped roots. Send no HTTP requests, credentials or chat messages.
#[test]
#[ignore = "requires direct internet access to the application TLS endpoints"]
fn service_handshakes() {
    use std::net::{SocketAddr, TcpStream, ToSocketAddrs};
    use std::time::Duration;
    const TIMEOUT: Duration = Duration::from_secs(5);

    fn handshake(client: &impl Client, host: &str, addr: SocketAddr) -> io::Result<()> {
        let tcp = TcpStream::connect_timeout(&addr, TIMEOUT)?;
        tcp.set_read_timeout(Some(TIMEOUT))?;
        tcp.set_write_timeout(Some(TIMEOUT))?;
        // Rustls defers the handshake until the first I/O.
        client.open(host, tcp)?.flush()
    }

    let reference = Reference::new(None, false);
    let native = Candidate::new(None, false);
    let mut failures = Vec::new();
    for host in [
        "api.github.com",
        "github.com",
        "irc-ws.chat.twitch.tv",
        "api.arrowcloud.dance",
        "stepmaniaonline.net",
    ] {
        let addresses = match (host, 443).to_socket_addrs() {
            Ok(a) => a,
            Err(e) => {
                failures.push(format!("{host}: {e}"));
                continue;
            }
        };
        let mut last = None;
        for addr in addresses {
            let a = handshake(&reference, host, addr);
            let b = handshake(&native, host, addr);
            eprintln!("{host} {addr} Rustls {a:?}, native {b:?}");
            let stop = a.is_ok() || b.is_ok();
            last = Some((a, b));
            if stop {
                break;
            }
        }
        if !matches!(last, Some((Ok(()), Ok(())))) {
            failures.push(format!("{host}: {last:?}"));
        }
    }
    assert!(failures.is_empty(), "{failures:#?}");
}
