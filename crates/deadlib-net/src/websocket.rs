//! WebSocket connections for the online workers. Reuse the HTTPS client's
//! TLS configuration and trust roots on an already connected TCP socket.
pub use crate::http::transport::Stream;
use crate::http::{transport::TlsConfig, uri::Endpoint};
pub use deadlib_websocket::{Error, Limits, Message, WebSocket, accept_key};
use std::net::{TcpStream, ToSocketAddrs};

pub type Socket = WebSocket<Stream>;

fn endpoint(url: &str) -> Result<Endpoint<'_>, Error> {
    Endpoint::parse(url, true).map_err(|e| Error::Transport(e.to_string()))
}

fn upgrade(
    tcp: TcpStream,
    uri: &Endpoint<'_>,
    host: &str,
    limits: Limits,
    tls: &TlsConfig,
) -> Result<Socket, Error> {
    let stream = Stream::Plain(tcp);
    let stream = if uri.secure {
        stream.secure(uri.host, tls)?
    } else {
        stream
    };
    let path = uri.path;
    if path.starts_with('?') {
        return WebSocket::client(stream, host, &format!("/{path}"), limits);
    }
    WebSocket::client(stream, host, path, limits)
}

/// Upgrade a TCP socket using the same TLS configuration as an HTTP agent.
/// Cloning the Arc shares the session cache. Plain ws:// connections ignore TLS.
pub fn client_with_tls_config(
    url: &str,
    tcp: TcpStream,
    limits: Limits,
    config: std::sync::Arc<crate::TlsClientConfig>,
) -> Result<Socket, Error> {
    let uri = endpoint(url)?;
    upgrade(tcp, &uri, uri.authority, limits, &Some(config)).map_err(describe)
}

fn describe(e: Error) -> Error {
    if let Error::Http { status, .. } = e {
        let reason = match status {
            301 => "Moved Permanently",
            302 => "Found",
            303 => "See Other",
            307 => "Temporary Redirect",
            308 => "Permanent Redirect",
            400 => "Bad Request",
            401 => "Unauthorized",
            403 => "Forbidden",
            404 => "Not Found",
            405 => "Method Not Allowed",
            408 => "Request Timeout",
            410 => "Gone",
            426 => "Upgrade Required",
            429 => "Too Many Requests",
            500 => "Internal Server Error",
            501 => "Not Implemented",
            502 => "Bad Gateway",
            503 => "Service Unavailable",
            504 => "Gateway Timeout",
            _ => "<unknown status code>",
        };
        return Error::Transport(format!("HTTP error: {status} {reason}"));
    }
    e
}

/// Upgrade a worker-selected stream without repeating DNS or redirecting it.
pub fn client(url: &str, tcp: TcpStream, limits: Limits) -> Result<Socket, Error> {
    let uri = endpoint(url)?;
    upgrade(tcp, &uri, uri.authority, limits, &None).map_err(describe)
}

/// Blocking connect with the same three-redirect allowance as the prior client.
pub fn connect(url: &str) -> Result<Socket, Error> {
    let original = endpoint(url)?;
    let host = original.authority;
    let mut next = url.to_owned();
    for attempt in 0..=3 {
        let uri = endpoint(&next)?;
        let (ip, port) = (uri.host, uri.port);
        let mut addresses = (ip, port).to_socket_addrs()?;
        let tcp = addresses
            .find_map(|addr| TcpStream::connect(addr).ok())
            .ok_or_else(|| Error::Transport(format!("URL error: Unable to connect to {next}")))?;
        tcp.set_nodelay(true)?;
        match upgrade(tcp, &uri, host, Limits::default(), &None) {
            Err(Error::Http {
                status: 300..=399,
                location: Some(url),
            }) if attempt < 3 => next = url,
            result => return result.map_err(describe),
        }
    }
    unreachable!()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        io::{BufRead, BufReader, Write},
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
