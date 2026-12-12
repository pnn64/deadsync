//! WebSocket connections for the online workers. Reuse the HTTPS client's
//! rustls provider and trust roots on an already connected TCP socket.
pub use deadlib_websocket::{Error, Limits, Message, WebSocket, accept_key};
use std::io::{self, Read, Write};
use std::net::{TcpStream, ToSocketAddrs};
use std::sync::Arc;
use ureq::http::{StatusCode, Uri};
use ureq::unversioned::resolver::{DefaultResolver, ResolvedSocketAddrs};
use ureq::unversioned::transport::{
    Buffers, ConnectionDetails, Connector, LazyBuffers, NextTimeout, RustlsConnector, Transport,
    TransportAdapter, time::Instant,
};

pub type Socket = WebSocket<Stream>;

pub struct Stream(Inner);

enum Inner {
    Plain(TcpStream),
    Tls {
        tcp: Arc<TcpStream>,
        stream: TransportAdapter,
    },
}

impl Stream {
    pub fn tcp(&self) -> &TcpStream {
        match &self.0 {
            Inner::Plain(tcp) => tcp,
            Inner::Tls { tcp, .. } => tcp,
        }
    }

    pub fn is_plain(&self) -> bool {
        matches!(self.0, Inner::Plain(_))
    }
}

impl Read for Stream {
    fn read(&mut self, data: &mut [u8]) -> io::Result<usize> {
        match &mut self.0 {
            Inner::Plain(tcp) => tcp.read(data),
            Inner::Tls { stream, .. } => stream.read(data),
        }
    }
}

impl Write for Stream {
    fn write(&mut self, data: &[u8]) -> io::Result<usize> {
        match &mut self.0 {
            Inner::Plain(tcp) => tcp.write(data),
            Inner::Tls { stream, .. } => stream.write(data),
        }
    }
    fn flush(&mut self) -> io::Result<()> {
        match &mut self.0 {
            Inner::Plain(tcp) => tcp.flush(),
            Inner::Tls { stream, .. } => stream.flush(),
        }
    }
}

// Forward I/O without changing the worker's socket timeouts. In particular
// Twitch switches from the handshake deadline to a 100 ms cancellation poll.
#[derive(Debug)]
struct Connected {
    tcp: Arc<TcpStream>,
    buffers: LazyBuffers,
}

impl Transport for Connected {
    fn buffers(&mut self) -> &mut dyn Buffers {
        &mut self.buffers
    }
    fn transmit_output(&mut self, amount: usize, _: NextTimeout) -> Result<(), ureq::Error> {
        (&*self.tcp).write_all(&self.buffers.output()[..amount])?;
        Ok(())
    }
    fn await_input(&mut self, _: NextTimeout) -> Result<bool, ureq::Error> {
        let n = (&*self.tcp).read(self.buffers.input_append_buf())?;
        self.buffers.input_appended(n);
        Ok(n != 0)
    }
    fn is_open(&mut self) -> bool {
        true
    }
}

fn secure(tcp: Arc<TcpStream>, authority: &str) -> Result<TransportAdapter, Error> {
    let uri = format!("https://{authority}/")
        .parse::<Uri>()
        .map_err(|e| Error::Transport(format!("HTTP format error: {e}")))?;
    let addr = tcp.peer_addr()?;
    let mut addrs = ResolvedSocketAddrs::from_fn(|_| addr);
    addrs.push(addr);
    let config = ureq::config::Config::default();
    let resolver = DefaultResolver::default();
    let details = ConnectionDetails {
        uri: &uri,
        addrs,
        config: &config,
        request_level: false,
        resolver: &resolver,
        now: Instant::now(),
        timeout: NextTimeout::default(),
        current_time: Arc::new(Instant::now),
        run_connector: Arc::new(|_| {
            Err(io::Error::other("WebSocket stream already connected").into())
        }),
        register_shutdown: Arc::new(|_| Ok(())),
    };
    let stream = Connected {
        tcp,
        buffers: LazyBuffers::new(16384, 16384),
    };
    let tls = RustlsConnector::default()
        .connect(&details, Some(stream))
        .map_err(ureq::Error::into_io)?
        .filter(Transport::is_tls)
        .ok_or_else(|| Error::Transport("Unsupported WebSocket TLS transport".into()))?;
    Ok(TransportAdapter::new(tls.boxed(), details.current_time))
}

fn endpoint(url: &str) -> Result<Uri, Error> {
    let uri = url
        .parse::<Uri>()
        .map_err(|e| Error::Transport(format!("HTTP format error: {e}")))?;
    if !matches!(uri.scheme_str(), Some("ws" | "wss")) {
        return Err(Error::Transport(
            "URL error: URL scheme not supported".into(),
        ));
    }
    if uri.host().is_none() {
        return Err(Error::Transport(
            "URL error: No host name in the URL".into(),
        ));
    }
    Ok(uri)
}

fn upgrade(tcp: TcpStream, uri: &Uri, host: &str, limits: Limits) -> Result<Socket, Error> {
    let inner = if uri.scheme_str() == Some("wss") {
        let tcp = Arc::new(tcp);
        let stream = secure(tcp.clone(), uri.authority().unwrap().as_str())?;
        Inner::Tls { tcp, stream }
    } else {
        Inner::Plain(tcp)
    };
    let path = uri.path_and_query().map_or("/", |v| v.as_str());
    WebSocket::client(Stream(inner), host, path, limits)
}

fn describe(e: Error) -> Error {
    if let Error::Http { status, .. } = e
        && let Ok(code) = StatusCode::from_u16(status)
    {
        return Error::Transport(format!("HTTP error: {code}"));
    }
    e
}

/// Upgrade a worker-selected stream without repeating DNS or redirecting it.
pub fn client(url: &str, tcp: TcpStream, limits: Limits) -> Result<Socket, Error> {
    let uri = endpoint(url)?;
    upgrade(tcp, &uri, uri.authority().unwrap().as_str(), limits).map_err(describe)
}

/// Blocking connect with the same three-redirect allowance as the prior client.
pub fn connect(url: &str) -> Result<Socket, Error> {
    let original = endpoint(url)?;
    let host = original.authority().unwrap().as_str();
    let mut uri = original.clone();
    for attempt in 0..=3 {
        let port = uri
            .port_u16()
            .unwrap_or(if uri.scheme_str() == Some("wss") {
                443
            } else {
                80
            });
        let ip = uri.host().unwrap().trim_matches(['[', ']']);
        let mut addresses = (ip, port).to_socket_addrs()?;
        let tcp = addresses
            .find_map(|addr| TcpStream::connect(addr).ok())
            .ok_or_else(|| Error::Transport(format!("URL error: Unable to connect to {uri}")))?;
        tcp.set_nodelay(true)?;
        match upgrade(tcp, &uri, host, Limits::default()) {
            Err(Error::Http {
                status: 300..=399,
                location: Some(url),
            }) if attempt < 3 => uri = endpoint(&url)?,
            result => return result.map_err(describe),
        }
    }
    unreachable!()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        io::{BufRead, BufReader},
        net::TcpListener,
        thread,
        time::Duration,
    };

    fn request(listener: &TcpListener) -> (TcpStream, Vec<String>) {
        let (tcp, _) = listener.accept().unwrap();
        tcp.set_read_timeout(Some(Duration::from_secs(3))).unwrap();
        let lines = BufReader::new(&tcp)
            .lines()
            .map(Result::unwrap)
            .take_while(|line| !line.is_empty())
            .collect();
        (tcp, lines)
    }

    #[test]
    fn redirect_keeps_query_and_upgrade_tail() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let peer = thread::spawn(move || {
            let (mut tcp, lines) = request(&listener);
            assert_eq!(lines[0], "GET / HTTP/1.1");
            write!(
                tcp,
                "HTTP/1.1 302 Found\r\nLocation: ws://{address}/socket?mode=1\r\n\r\n"
            )
            .unwrap();
            drop(tcp);
            let (mut tcp, lines) = request(&listener);
            assert_eq!(lines[0], "GET /socket?mode=1 HTTP/1.1");
            assert_eq!(lines[1], format!("Host: {address}"));
            assert_eq!(
                &lines[2..5],
                [
                    "Connection: Upgrade",
                    "Upgrade: websocket",
                    "Sec-WebSocket-Version: 13"
                ]
            );
            let nonce = lines[5].strip_prefix("Sec-WebSocket-Key: ").unwrap();
            let key = accept_key(nonce.as_bytes().try_into().unwrap());
            let response = format!(
                "HTTP/1.1 101 Switching Protocols\r\nupgrade: WebSocket\r\nCONNECTION: upgrade\r\nSec-WebSocket-Accept: {}\r\n\r\n",
                std::str::from_utf8(&key).unwrap()
            );
            tcp.write_all(&[response.as_bytes(), b"\x81\x02ok\x88\x00"].concat())
                .unwrap();
        });
        let mut ws = connect(&format!("ws://{address}")).unwrap();
        assert_eq!(ws.read().unwrap(), Message::Text("ok"));
        assert_eq!(ws.read().unwrap(), Message::Close(None));
        peer.join().unwrap();
    }

    #[test]
    fn blocking_connect_stops_after_three_redirects() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let peer = thread::spawn(move || {
            for _ in 0..4 {
                let (mut tcp, _) = request(&listener);
                write!(
                    tcp,
                    "HTTP/1.1 301 Moved Permanently\r\nLocation: ws://{address}/again\r\n\r\n"
                )
                .unwrap();
            }
        });
        assert_eq!(
            connect(&format!("ws://{address}"))
                .err()
                .unwrap()
                .to_string(),
            "HTTP error: 301 Moved Permanently"
        );
        peer.join().unwrap();
    }
}
