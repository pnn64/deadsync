use super::{Error, Time, uri::Endpoint};
use rustls::{ClientConfig, ClientConnection, StreamOwned, pki_types::ServerName};
use std::{
    io::{self, Read, Write},
    net::{IpAddr, SocketAddr, TcpStream, ToSocketAddrs},
    sync::{Arc, LazyLock, mpsc},
    time::{Duration, Instant},
};

pub(crate) static TLS: LazyLock<Arc<ClientConfig>> = LazyLock::new(|| {
    let store = rustls::RootCertStore {
        roots: webpki_roots::TLS_SERVER_ROOTS.to_vec(),
    };
    Arc::new(
        ClientConfig::builder()
            .with_root_certificates(store)
            .with_no_client_auth(),
    )
});

pub enum Stream {
    Plain(TcpStream),
    Tls(Box<StreamOwned<ClientConnection, Stream>>),
}

impl Stream {
    pub fn tcp(&self) -> &TcpStream {
        match self {
            Self::Plain(tcp) => tcp,
            Self::Tls(tls) => tls.sock.tcp(),
        }
    }

    pub fn is_plain(&self) -> bool {
        matches!(self, Self::Plain(_))
    }

    pub(crate) fn secure(self, host: &str, config: Arc<ClientConfig>) -> io::Result<Self> {
        let name = ServerName::try_from(host.to_owned()).map_err(io::Error::other)?;
        let conn = ClientConnection::new(config, name).map_err(io::Error::other)?;
        Ok(Self::Tls(Box::new(StreamOwned::new(conn, self))))
    }
}

impl Read for Stream {
    fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
        match self {
            Self::Plain(s) => s.read(out),
            Self::Tls(s) => s.read(out),
        }
    }
}
impl Write for Stream {
    fn write(&mut self, data: &[u8]) -> io::Result<usize> {
        match self {
            Self::Plain(s) => s.write(data),
            Self::Tls(s) => s.write(data),
        }
    }
    fn flush(&mut self) -> io::Result<()> {
        match self {
            Self::Plain(s) => s.flush(),
            Self::Tls(s) => s.flush(),
        }
    }
}

pub(super) fn remaining(deadline: Option<Instant>) -> io::Result<Option<Duration>> {
    match deadline {
        None => Ok(None),
        Some(end) => end
            .checked_duration_since(Instant::now())
            .filter(|t| !t.is_zero())
            .map(Some)
            .ok_or_else(|| io::ErrorKind::TimedOut.into()),
    }
}

pub(super) fn until(global: Option<Instant>, phase: Option<Duration>) -> Option<Instant> {
    let end = phase.and_then(|t| Instant::now().checked_add(t));
    match (global, end) {
        (Some(a), Some(b)) => Some(a.min(b)),
        _ => global.or(end),
    }
}

fn dial(ep: Endpoint<'_>, time: Time) -> Result<Stream, Error> {
    let port = ep.port;
    let resolve = until(time.end, time.settings.resolve);
    let addrs = if let Ok(ip) = ep.host.parse::<IpAddr>() {
        vec![SocketAddr::new(ip, port)]
    } else if let Some(timeout) = remaining(resolve)? {
        let (send, recv) = mpsc::sync_channel(1);
        let host = ep.host.to_owned();
        std::thread::Builder::new().spawn(move || {
            let _ = send.send(
                (host.as_str(), port)
                    .to_socket_addrs()
                    .map(Iterator::collect),
            );
        })?;
        recv.recv_timeout(timeout).map_err(|_| {
            Error::Protocol(if resolve == time.end {
                "timeout: global"
            } else {
                "timeout: resolve"
            })
        })??
    } else {
        (ep.host, port).to_socket_addrs()?.collect()
    };
    let end = until(time.end, time.settings.connect);
    let mut last = Error::Protocol("host not found");
    for addr in addrs {
        let socket = match remaining(end)? {
            Some(timeout) => TcpStream::connect_timeout(&addr, timeout),
            None => TcpStream::connect(addr),
        };
        match socket {
            Ok(tcp) => {
                tcp.set_nodelay(true)?;
                let timeout = remaining(end)?;
                tcp.set_write_timeout(timeout)?;
                tcp.set_read_timeout(timeout)?;
                return Ok(Stream::Plain(tcp));
            }
            Err(e) if end != time.end && e.kind() == io::ErrorKind::TimedOut => {
                return Err(Error::Protocol("timeout: connect"));
            }
            Err(e) => last = e.into(),
        }
    }
    Err(last)
}

pub(super) struct Proxy {
    url: String,
    ignore: String,
    auth: Option<String>,
}

impl Proxy {
    pub fn from_env() -> Option<Self> {
        [
            "ALL_PROXY",
            "all_proxy",
            "HTTPS_PROXY",
            "https_proxy",
            "HTTP_PROXY",
            "http_proxy",
        ]
        .into_iter()
        .filter_map(|name| std::env::var(name).ok())
        .find_map(|value| {
            let (scheme, rest) = value.split_once("://").unwrap_or(("http", &value));
            let (auth, server) = rest
                .rsplit_once('@')
                .map_or((None, rest), |(a, b)| (Some(basic(a)), b));
            let url = format!("{scheme}://{server}");
            Endpoint::parse(&url, false).ok()?;
            let ignore = std::env::var("NO_PROXY")
                .or_else(|_| std::env::var("no_proxy"))
                .unwrap_or_default();
            Some(Self { url, ignore, auth })
        })
    }

    fn bypass(&self, host: &str) -> bool {
        self.ignore.split(',').map(str::trim).any(|s| {
            s == "*"
                || host.eq_ignore_ascii_case(s)
                || s.strip_prefix('*')
                    .or_else(|| s.starts_with('.').then_some(s))
                    .is_some_and(|tail| {
                        host.get(host.len().saturating_sub(tail.len())..)
                            .is_some_and(|v| v.eq_ignore_ascii_case(tail))
                    })
                || s.strip_suffix('*')
                    .or_else(|| s.ends_with('.').then_some(s))
                    .is_some_and(|head| {
                        host.get(..head.len())
                            .is_some_and(|v| v.eq_ignore_ascii_case(head))
                    })
        })
    }

    fn tunnel(
        &self,
        target: Endpoint<'_>,
        time: Time,
        tls: &Arc<ClientConfig>,
    ) -> Result<Stream, Error> {
        let ep = Endpoint::parse(&self.url, false)?;
        let mut s = dial(ep, time)?;
        if ep.secure {
            s = s.secure(ep.host, tls.clone())?;
        }
        let mut authority = target.host.to_owned();
        if authority.contains(':') {
            authority = format!("[{authority}]");
        }
        let port = target.port;
        write!(
            s,
            "CONNECT {authority}:{port} HTTP/1.1\r\nHost: {authority}:{port}\r\n"
        )?;
        if let Some(value) = &self.auth {
            write!(s, "Proxy-Authorization: Basic {value}\r\n")?;
        }
        s.write_all(b"\r\n")?;
        s.flush()?;
        let mut head = Vec::new();
        while !head.ends_with(b"\r\n\r\n") {
            if head.len() >= super::HEADER_LIMIT {
                return Err(Error::Protocol("proxy response too large"));
            }
            let mut byte = [0];
            s.read_exact(&mut byte)?;
            head.push(byte[0]);
        }
        if !head.starts_with(b"HTTP/1.1 200 ") && !head.starts_with(b"HTTP/1.0 200 ") {
            return Err(Error::Protocol("proxy CONNECT failed"));
        }
        Ok(s)
    }
}

fn basic(credentials: &str) -> String {
    const TABLE: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut bytes = Vec::new();
    let mut rest = credentials.as_bytes();
    while let Some((&b, tail)) = rest.split_first() {
        rest = tail;
        if b == b'%'
            && let Some(hex) = rest
                .get(..2)
                .and_then(|h| str::from_utf8(h).ok())
                .and_then(|s| u8::from_str_radix(s, 16).ok())
        {
            bytes.push(hex);
            rest = &rest[2..];
        } else {
            bytes.push(b);
        }
    }
    let mut out = String::new();
    for chunk in bytes.chunks(3) {
        let n = u32::from_be_bytes([
            0,
            chunk[0],
            *chunk.get(1).unwrap_or(&0),
            *chunk.get(2).unwrap_or(&0),
        ]);
        for i in 0..4 {
            out.push(if i > chunk.len() {
                '='
            } else {
                TABLE[((n >> (18 - i * 6)) & 63) as usize] as char
            });
        }
    }
    out
}

pub(super) fn connect(
    ep: Endpoint<'_>,
    time: Time,
    config: &super::Config,
) -> Result<Stream, Error> {
    let mut stream = if let Some(proxy) = config.proxy.as_ref().filter(|p| !p.bypass(ep.host)) {
        proxy.tunnel(ep, time, &config.tls)?
    } else {
        dial(ep, time)?
    };
    if ep.secure {
        stream = stream.secure(ep.host, config.tls.clone())?;
        stream.flush()?;
    }
    Ok(stream)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        io::{BufRead, BufReader},
        net::TcpListener,
    };

    #[test]
    fn proxy_credentials_stay_on_connect_request() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let proxy = Proxy {
            url: format!("http://{}", listener.local_addr().unwrap()),
            ignore: ".internal.test,local*,127.0.0.1".into(),
            auth: Some(basic("user:p%40ss")),
        };
        assert!(proxy.bypass("a.internal.test"));
        assert!(proxy.bypass("localhost"));
        assert!(!proxy.bypass("outside.test"));
        let peer = std::thread::spawn(move || {
            let (mut tcp, _) = listener.accept().unwrap();
            tcp.set_read_timeout(Some(Duration::from_secs(3))).unwrap();
            let headers = |tcp: &TcpStream| {
                BufReader::new(tcp)
                    .lines()
                    .map(Result::unwrap)
                    .take_while(|line| !line.is_empty())
                    .collect::<Vec<_>>()
            };
            let connect = headers(&tcp);
            assert_eq!(connect[0], "CONNECT outside.test:80 HTTP/1.1");
            assert!(
                connect
                    .iter()
                    .any(|line| line == "Proxy-Authorization: Basic dXNlcjpwQHNz")
            );
            tcp.write_all(b"HTTP/1.1 200 Connection established\r\n\r\n")
                .unwrap();
            let get = headers(&tcp);
            assert_eq!(get[0], "GET /resource HTTP/1.1");
            assert!(
                !get.iter()
                    .any(|line| line.to_ascii_lowercase().contains("authorization"))
            );
            tcp.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\nok")
                .unwrap();
        });
        let mut config =
            crate::HttpAgent::config_builder().timeout_global(Some(Duration::from_secs(3)));
        config.proxy = Some(proxy);
        let response = config
            .build()
            .get("http://outside.test/resource")
            .call()
            .unwrap();
        assert_eq!(response.into_body().read_to_vec().unwrap(), b"ok");
        peer.join().unwrap();
    }
}
