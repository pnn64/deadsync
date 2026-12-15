//! Blocking HTTP/1.1 for game services, the workshop and updater.
mod body;
mod cookie;
#[cfg(test)]
mod tests;
pub(crate) mod transport;
pub(crate) mod uri;
pub use body::Response;
use std::{
    fmt,
    io::{self, Read, Write},
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};
use transport::{Proxy, Stream, remaining};
use uri::Endpoint;
const HEADER_LIMIT: usize = 64 * 1024;

#[derive(Debug)]
pub enum Error {
    StatusCode(u16),
    Io(io::Error),
    Protocol(&'static str),
    Limit(u64),
}
impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::StatusCode(n) => write!(f, "http status: {n}"),
            Self::Io(e)
                if matches!(
                    e.kind(),
                    io::ErrorKind::TimedOut | io::ErrorKind::WouldBlock
                ) =>
            {
                f.write_str("timeout: global")
            }
            Self::Io(e) => write!(f, "io: {e}"),
            Self::Protocol(s) => f.write_str(s),
            Self::Limit(n) => write!(f, "the response body is larger than request limit: {n}"),
        }
    }
}
impl std::error::Error for Error {}
impl From<io::Error> for Error {
    fn from(e: io::Error) -> Self {
        match e.downcast::<Self>() {
            Ok(e) => e,
            Err(e) => Self::Io(e),
        }
    }
}

#[derive(Default, Clone, Copy)]
pub struct Timeouts {
    pub global: Option<Duration>,
    pub resolve: Option<Duration>,
    pub connect: Option<Duration>,
    pub recv_body: Option<Duration>,
}
#[derive(Clone, Copy)]
struct Time {
    settings: Timeouts,
    end: Option<Instant>,
    stall: Option<Duration>,
}

pub struct Config {
    pub user_agent: String,
    pub timeouts: Timeouts,
    pub max_idle_connections: usize,
    pub max_idle_connections_per_host: usize,
    tls: transport::TlsConfig,
    proxy: Option<Proxy>,
}
impl Default for Config {
    fn default() -> Self {
        Self {
            user_agent: "DeadSync".into(),
            timeouts: Timeouts::default(),
            max_idle_connections: 10,
            max_idle_connections_per_host: 3,
            tls: None,
            proxy: Proxy::from_env(),
        }
    }
}
impl Config {
    pub fn user_agent(mut self, v: impl AsRef<str>) -> Self {
        self.user_agent = v.as_ref().into();
        self
    }
    pub fn timeout_global(mut self, v: Option<Duration>) -> Self {
        self.timeouts.global = v;
        self
    }
    pub fn timeout_connect(mut self, v: Option<Duration>) -> Self {
        self.timeouts.connect = v;
        self
    }
    pub fn timeout_resolve(mut self, v: Option<Duration>) -> Self {
        self.timeouts.resolve = v;
        self
    }
    pub fn timeout_recv_body(mut self, v: Option<Duration>) -> Self {
        self.timeouts.recv_body = v;
        self
    }
    pub fn max_idle_connections(mut self, v: usize) -> Self {
        self.max_idle_connections = v;
        self
    }
    pub fn max_idle_connections_per_host(mut self, v: usize) -> Self {
        self.max_idle_connections_per_host = v;
        self
    }
    /// Configure HTTPS, including HTTPS connections to a proxy. The same
    /// configuration can be shared with [crate::websocket::client_with_tls_config].
    ///
    /// ```
    /// use deadlib_net::{HttpAgent, TlsConfigBuilder};
    /// use std::sync::Arc;
    /// let tls = TlsConfigBuilder::default()
    ///     .alpn_protocols(&[b"http/1.1"])?
    ///     .build();
    /// let agent = HttpAgent::config_builder().tls_config(Arc::new(tls)).build();
    /// # Ok::<(), std::io::Error>(())
    /// ```
    pub fn tls_config(mut self, v: Arc<crate::TlsClientConfig>) -> Self {
        self.tls = Some(v);
        self
    }
    pub fn build(self) -> HttpAgent {
        HttpAgent(Arc::new(Shared {
            config: self,
            idle: Mutex::default(),
            cookies: Mutex::default(),
        }))
    }
}

struct Connection {
    stream: Stream,
    authority: String,
    secure: bool,
    buf: Vec<u8>,
    start: usize,
    end: usize,
    read_ms: Option<u128>,
}
impl Connection {
    fn matches(&self, authority: &str, secure: bool) -> bool {
        self.secure == secure && self.authority.eq_ignore_ascii_case(authority)
    }
    fn open(&self) -> bool {
        let tcp = self.stream.tcp();
        if tcp.set_nonblocking(true).is_err() {
            return false;
        }
        let idle = tcp
            .peek(&mut [0])
            .is_err_and(|e| e.kind() == io::ErrorKind::WouldBlock);
        tcp.set_nonblocking(false).is_ok() && idle
    }
}
struct Shared {
    config: Config,
    idle: Mutex<Vec<(Instant, Connection)>>,
    cookies: Mutex<cookie::Jar>,
}
impl Shared {
    fn acquire(&self, ep: Endpoint<'_>, post: bool) -> Option<Connection> {
        let mut idle = self.idle.lock().unwrap();
        let now = Instant::now();
        idle.retain(|(since, _)| now.duration_since(*since) < Duration::from_secs(15));
        let index = idle
            .iter()
            .rposition(|(_, c)| c.matches(ep.authority, ep.secure))?;
        let (_, c) = idle.remove(index);
        drop(idle);
        (!post || c.open()).then_some(c)
    }
    fn recycle(&self, c: Connection) {
        let max = self.config.max_idle_connections;
        let per_host = self.config.max_idle_connections_per_host;
        if max == 0 || per_host == 0 {
            return;
        }
        let mut idle = self.idle.lock().unwrap();
        let excess = idle
            .iter()
            .enumerate()
            .rev()
            .filter(|(_, (_, conn))| conn.matches(&c.authority, c.secure))
            .nth(per_host - 1)
            .map(|(i, _)| i);
        if let Some(i) = excess {
            idle.remove(i);
        } else if idle.len() >= max {
            idle.remove(0);
        }
        idle.push((Instant::now(), c));
    }
}

#[derive(Clone)]
pub struct HttpAgent(Arc<Shared>);
impl HttpAgent {
    pub fn config_builder() -> Config {
        Config::default()
    }
    pub fn config(&self) -> &Config {
        &self.0.config
    }
    pub fn get(&self, url: impl AsRef<str>) -> Request<'_> {
        Request::new(self, url.as_ref(), false)
    }
    pub fn post(&self, url: impl AsRef<str>) -> Request<'_> {
        Request::new(self, url.as_ref(), true)
    }
    /// A request with a body, as POST is, sent as PUT: for uploads to
    /// presigned storage URLs, which are signed for one method.
    pub fn put(&self, url: impl AsRef<str>) -> Request<'_> {
        Request {
            put: true,
            ..Request::new(self, url.as_ref(), true)
        }
    }
}

fn token(bytes: &[u8]) -> bool {
    !bytes.is_empty()
        && bytes.iter().all(|b| {
            b.is_ascii_alphanumeric() || b"!#$%&'*+-.^_~|".contains(b) || matches!(b, 39 | 96)
        })
}
fn valid_value(bytes: &[u8]) -> bool {
    bytes.iter().all(|&b| b == 9 || (b >= 32 && b != 127))
}

pub struct Request<'a> {
    agent: &'a HttpAgent,
    url: String,
    headers: String,
    post: bool,
    /// Sent as PUT; otherwise handled as `post`.
    put: bool,
    errors: bool,
    stall: Option<Duration>,
    invalid: bool,
}
impl<'a> Request<'a> {
    fn new(agent: &'a HttpAgent, url: &str, post: bool) -> Self {
        let url = url.split('#').next().unwrap().to_owned();
        Self {
            agent,
            url,
            headers: String::new(),
            post,
            put: false,
            errors: true,
            stall: None,
            invalid: false,
        }
    }
    pub fn timeout_per_read(mut self, v: Option<Duration>) -> Self {
        self.stall = v;
        self
    }
    pub fn http_status_as_error(mut self, v: bool) -> Self {
        self.errors = v;
        self
    }
    pub fn header(mut self, key: impl AsRef<str>, value: impl AsRef<str>) -> Self {
        let (key, value) = (key.as_ref(), value.as_ref());
        if !token(key.as_bytes())
            || !valid_value(value.as_bytes())
            || ["host", "transfer-encoding", "content-length", "connection"]
                .iter()
                .any(|k| key.eq_ignore_ascii_case(k))
        {
            self.invalid = true;
            return self;
        }
        if self.headers.is_empty() {
            self.headers.reserve(128);
        }
        self.headers.push_str(key);
        self.headers.push_str(": ");
        self.headers.push_str(value);
        self.headers.push_str("\r\n");
        self
    }
    pub fn query(mut self, k: impl AsRef<str>, v: impl AsRef<str>) -> Self {
        let sep = if self.url.contains('?') { '&' } else { '?' };
        if self.url.len() == self.url.capacity() {
            self.url.reserve(96);
        }
        self.url.push(sep);
        uri::encode(&mut self.url, k.as_ref(), false);
        self.url.push('=');
        uri::encode(&mut self.url, v.as_ref(), false);
        self
    }
    pub fn call(self) -> Result<Response, Error> {
        self.execute(&[])
    }
    pub fn send(mut self, body: impl AsRef<[u8]>) -> Result<Response, Error> {
        self.post = true;
        self.execute(body.as_ref())
    }
    pub fn send_form<K: AsRef<str>, V: AsRef<str>>(
        self,
        pairs: impl IntoIterator<Item = (K, V)>,
    ) -> Result<Response, Error> {
        let mut form = String::with_capacity(128);
        for (k, v) in pairs {
            if !form.is_empty() {
                form.push('&');
            }
            uri::encode(&mut form, k.as_ref(), true);
            form.push('=');
            uri::encode(&mut form, v.as_ref(), true);
        }
        self.header("Content-Type", "application/x-www-form-urlencoded")
            .send(form)
    }

    fn serialize(
        &self,
        ep: Endpoint<'_>,
        redirect: bool,
        body: &[u8],
        out: &mut Vec<u8>,
    ) -> Result<(), Error> {
        out.clear();
        out.extend_from_slice(match (self.put, self.post) {
            (true, _) => b"PUT ",
            (false, true) => b"POST ",
            (false, false) => b"GET ",
        });
        if ep.path.starts_with('?') {
            out.push(b'/');
        }
        out.extend_from_slice(ep.path.as_bytes());
        write!(out, " HTTP/1.1\r\nhost: {}\r\n", ep.authority)?;
        let (mut encoding, mut user, mut accept) = (false, false, false);
        for line in self.headers.lines() {
            let name = line.split_once(':').unwrap().0;
            if redirect
                && ["authorization", "cookie", "proxy-authorization"]
                    .iter()
                    .any(|s| name.eq_ignore_ascii_case(s))
            {
                continue;
            }
            encoding |= name.eq_ignore_ascii_case("accept-encoding");
            user |= name.eq_ignore_ascii_case("user-agent");
            accept |= name.eq_ignore_ascii_case("accept");
            out.extend_from_slice(line.as_bytes());
            out.extend_from_slice(b"\r\n");
        }
        if !encoding {
            out.extend_from_slice(b"accept-encoding: gzip\r\n");
        }
        if self.post {
            write!(out, "content-length: {}\r\n", body.len())?;
        }
        if !user {
            write!(out, "user-agent: {}\r\n", self.agent.config().user_agent)?;
        }
        if !accept {
            out.extend_from_slice(b"accept: */*\r\n");
        }
        self.agent.0.cookies.lock().unwrap().append(ep, out);
        out.extend_from_slice(b"\r\n");
        if body.len() <= 4096 {
            out.extend_from_slice(body);
        }
        Ok(())
    }

    fn execute(mut self, mut body: &[u8]) -> Result<Response, Error> {
        let shared = &self.agent.0;
        let config = &shared.config;
        if self.invalid || !valid_value(config.user_agent.as_bytes()) {
            return Err(Error::Protocol(
                "HTTP format error: failed to parse header value",
            ));
        }
        let time = Time {
            settings: config.timeouts,
            end: transport::until(None, config.timeouts.global),
            stall: self.stall,
        };
        let mut request = Vec::with_capacity(512);
        for hop in 0..=10 {
            let ep = Endpoint::parse(&self.url, false)?;
            self.serialize(ep, hop != 0, body, &mut request)?;
            let mut cached = shared.acquire(ep, self.post);
            let mut response = loop {
                let reused = cached.is_some();
                let mut conn = if let Some(c) = cached.take() {
                    c
                } else {
                    let stream = transport::connect(ep, time, config)?;
                    stream.tcp().set_read_timeout(None)?;
                    Connection {
                        stream,
                        authority: ep.authority.into(),
                        secure: ep.secure,
                        buf: vec![0; HEADER_LIMIT],
                        start: 0,
                        end: 0,
                        read_ms: None,
                    }
                };
                conn.stream.tcp().set_write_timeout(remaining(time.end)?)?;
                let result = (|| {
                    conn.stream.write_all(&request)?;
                    if body.len() > 4096 {
                        conn.stream.write_all(body)?;
                    }
                    conn.stream.flush()?;
                    conn.response(time)
                })();
                match result {
                    Ok(head) => break conn.body(shared.clone(), head, time)?,
                    Err(e)
                        if reused
                            && !self.post
                            && conn.end == 0
                            && matches!(
                                e.kind(),
                                io::ErrorKind::UnexpectedEof
                                    | io::ErrorKind::BrokenPipe
                                    | io::ErrorKind::ConnectionReset
                                    | io::ErrorKind::ConnectionAborted
                            ) =>
                    {
                        continue;
                    }
                    Err(e) => return Err(e.into()),
                }
            };
            for value in response.headers().values("set-cookie") {
                shared.cookies.lock().unwrap().store(ep, value);
            }
            let status = response.status().as_u16();
            if self.errors && (400..600).contains(&status) {
                return Err(Error::StatusCode(status));
            }
            if !(300..400).contains(&status) || status == 304 {
                return Ok(response);
            }
            if self.post && matches!(status, 307 | 308) {
                return Err(Error::Protocol("redirect failed"));
            }
            let location = response
                .headers()
                .get("location")
                .ok_or(Error::Protocol("redirect failed"))?;
            self.url = ep.redirect(location.to_str()?)?;
            self.post = false;
            self.put = false;
            body = &[];
            io::copy(&mut response.body_mut().take(65536), &mut io::sink())?;
        }
        Err(Error::Protocol("too many redirects"))
    }
}
