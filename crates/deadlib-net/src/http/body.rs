use super::{
    Connection, Error, HEADER_LIMIT, Shared, Time,
    transport::{remaining, until},
};
use deadlib_compress::gzip;
use std::{
    io::{self, Read},
    sync::Arc,
    time::{Duration, Instant},
};

const DEFAULT_LIMIT: u64 = 10 * 1024 * 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Status(pub(super) u16);
impl Status {
    pub fn as_u16(self) -> u16 {
        self.0
    }
    pub fn is_success(self) -> bool {
        (200..300).contains(&self.0)
    }
}
pub struct Response {
    status: Status,
    headers: Headers,
    body: Body,
}
impl Response {
    pub fn status(&self) -> Status {
        self.status
    }
    pub fn headers(&self) -> &Headers {
        &self.headers
    }
    pub fn body(&self) -> &Body {
        &self.body
    }
    pub fn body_mut(&mut self) -> &mut Body {
        &mut self.body
    }
    pub fn into_body(self) -> Body {
        self.body
    }
    #[cfg(test)]
    pub(crate) fn fixture(reader: impl Read + Send + Sync + 'static, len: Option<u64>) -> Self {
        Self {
            status: Status(200),
            headers: Headers::default(),
            body: Body {
                source: Source::Fixture(Box::new(reader)),
                len,
            },
        }
    }
}

#[derive(Default)]
pub struct Headers {
    raw: Vec<u8>,
    decoded: bool,
}
#[derive(Clone, Copy)]
pub struct Value<'a>(&'a [u8]);
impl<'a> Value<'a> {
    pub fn to_str(self) -> Result<&'a str, Error> {
        if self.0.is_ascii() {
            Ok(str::from_utf8(self.0).unwrap())
        } else {
            Err(Error::Protocol("invalid header value"))
        }
    }
}
impl Headers {
    fn fields(&self) -> impl Iterator<Item = (&[u8], &[u8])> {
        self.raw.split(|&b| b == b'\n').filter_map(|line| {
            let i = line.iter().position(|&b| b == b':')?;
            Some((&line[..i], line[i + 1..].trim_ascii()))
        })
    }
    pub fn get(&self, key: &str) -> Option<Value<'_>> {
        if self.decoded
            && (key.eq_ignore_ascii_case("content-encoding")
                || key.eq_ignore_ascii_case("content-length"))
        {
            return None;
        }
        self.fields()
            .find(|(k, _)| k.eq_ignore_ascii_case(key.as_bytes()))
            .map(|(_, v)| Value(v))
    }
    pub(super) fn values(&self, key: &str) -> impl Iterator<Item = &str> {
        self.fields()
            .filter(move |(k, _)| k.eq_ignore_ascii_case(key.as_bytes()))
            .filter_map(|(_, v)| Value(v).to_str().ok())
    }
}

enum Framing {
    Length(u64),
    Chunked { left: u64, separator: bool },
    Close,
}

pub(super) struct Wire {
    shared: Arc<Shared>,
    conn: Option<Connection>,
    framing: Framing,
    reuse: bool,
    end: Option<Instant>,
    stall: Option<Duration>,
    body_deadline: bool,
}

fn invalid() -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, "invalid HTTP response")
}
fn eof() -> io::Error {
    io::Error::new(io::ErrorKind::UnexpectedEof, "Peer disconnected")
}

impl Connection {
    fn line(&mut self, end: Option<Instant>, stall: Option<Duration>) -> io::Result<&[u8]> {
        let mut scanned = self.start;
        loop {
            if let Some(i) = self.buf[scanned..self.end].iter().position(|&b| b == b'\n') {
                let line = &self.buf[self.start..scanned + i];
                self.start = scanned + i + 1;
                return line.strip_suffix(b"\r").ok_or_else(invalid);
            }
            if self.start != 0 {
                self.buf.copy_within(self.start..self.end, 0);
                self.end -= self.start;
                self.start = 0;
            }
            if self.end == self.buf.len() {
                return Err(invalid());
            }
            scanned = self.end;
            self.timeout(end, stall)?;
            let n = self.stream.read(&mut self.buf[self.end..])?;
            if n == 0 {
                return Err(eof());
            }
            self.end += n;
        }
    }

    fn timeout(&mut self, end: Option<Instant>, stall: Option<Duration>) -> io::Result<()> {
        let timeout = remaining(until(end, stall))?;
        // Both platforms round socket timeouts up to the nearest millisecond.
        let ms = timeout.map(|d| d.as_millis() + u128::from(d.subsec_nanos() % 1_000_000 != 0));
        if self.read_ms != ms {
            self.stream.tcp().set_read_timeout(timeout)?;
            self.read_ms = ms;
        }
        Ok(())
    }

    pub(super) fn response(&mut self, time: Time) -> io::Result<(Status, Headers, bool)> {
        loop {
            let line = self.line(time.end, time.stall)?;
            let mut pieces = line.split(|&b| b == b' ');
            let modern = match pieces.next() {
                Some(b"HTTP/1.1") => true,
                Some(b"HTTP/1.0") => false,
                _ => return Err(invalid()),
            };
            let code = pieces
                .next()
                .filter(|s| s.len() == 3 && s.iter().all(u8::is_ascii_digit))
                .ok_or_else(invalid)?;
            if code[0] == b'0' {
                return Err(invalid());
            }
            let status = u16::from(code[0] - 48) * 100
                + u16::from(code[1] - 48) * 10
                + u16::from(code[2] - 48);
            let mut data = Vec::with_capacity(256);
            loop {
                let line = self.line(time.end, time.stall)?;
                if line.is_empty() {
                    break;
                }
                let i = line.iter().position(|&c| c == b':').ok_or_else(invalid)?;
                if !super::token(&line[..i])
                    || !super::valid_value(&line[i + 1..])
                    || data.len() + line.len() + 2 > HEADER_LIMIT
                {
                    return Err(invalid());
                }
                data.extend_from_slice(line);
                data.push(b'\n');
            }
            if !(100..200).contains(&status) || status == 101 {
                return Ok((
                    Status(status),
                    Headers {
                        raw: data,
                        decoded: false,
                    },
                    modern,
                ));
            }
        }
    }

    pub(super) fn body(
        self,
        shared: Arc<Shared>,
        head: (Status, Headers, bool),
        time: Time,
    ) -> Result<Response, Error> {
        let (status, mut headers, mut reuse) = head;
        let mut gzip = false;
        let mut chunked = false;
        let mut length = None;
        for (k, v) in headers.fields() {
            if k.eq_ignore_ascii_case(b"content-length") {
                if v.is_empty() || !v.iter().all(u8::is_ascii_digit) {
                    return Err(invalid().into());
                }
                let n = str::from_utf8(v)
                    .unwrap()
                    .parse::<u64>()
                    .map_err(|_| invalid())?;
                if length.replace(n).is_some_and(|prev| prev != n) {
                    return Err(invalid().into());
                }
            } else if k.eq_ignore_ascii_case(b"transfer-encoding") {
                if !v.eq_ignore_ascii_case(b"chunked") || chunked {
                    return Err(invalid().into());
                }
                chunked = true;
            } else if k.eq_ignore_ascii_case(b"content-encoding") {
                gzip = v.eq_ignore_ascii_case(b"gzip");
            } else if k.eq_ignore_ascii_case(b"connection")
                && v.split(|&x| x == b',')
                    .any(|s| s.trim_ascii().eq_ignore_ascii_case(b"close"))
            {
                reuse = false;
            }
        }
        if status.0 < 200 || matches!(status.0, 204 | 304) {
            reuse &= status.0 >= 200;
            length = Some(0);
            chunked = false;
            gzip = false;
        }
        let framing = if chunked {
            if length.is_some() {
                reuse = false;
            }
            length = None;
            Framing::Chunked {
                left: 0,
                separator: false,
            }
        } else if let Some(n) = length {
            Framing::Length(n)
        } else {
            reuse = false;
            Framing::Close
        };
        let end = until(time.end, time.settings.recv_body);
        let mut wire = Wire {
            shared,
            conn: Some(self),
            framing,
            reuse,
            end,
            body_deadline: end != time.end,
            stall: time.stall,
        };
        if length == Some(0) {
            wire.release();
        }
        let source = if gzip {
            headers.decoded = true;
            length = None;
            Source::Compressed(wire)
        } else {
            Source::Plain(wire)
        };
        Ok(Response {
            status,
            headers,
            body: Body {
                source,
                len: length,
            },
        })
    }
}

impl Wire {
    fn release(&mut self) {
        if let Some(mut conn) = self.conn.take()
            && self.reuse
            && conn.start == conn.end
        {
            conn.start = 0;
            conn.end = 0;
            self.shared.recycle(conn);
        }
    }

    fn chunk(&mut self) -> io::Result<u64> {
        let conn = self.conn.as_mut().unwrap();
        if matches!(
            self.framing,
            Framing::Chunked {
                separator: true,
                ..
            }
        ) && !conn.line(self.end, self.stall)?.is_empty()
        {
            return Err(invalid());
        }
        let line = conn.line(self.end, self.stall)?;
        let digits = line.split(|&b| b == b';').next().unwrap().trim_ascii();
        if !digits.iter().all(u8::is_ascii_hexdigit) {
            return Err(invalid());
        }
        let n = u64::from_str_radix(str::from_utf8(digits).unwrap(), 16).map_err(|_| invalid())?;
        if n == 0 {
            let mut size = 0;
            loop {
                let line = match conn.line(self.end, self.stall) {
                    // A close just after the terminal zero chunk ends the body
                    // but leaves the connection unsuitable for reuse.
                    Err(e) if e.kind() == io::ErrorKind::UnexpectedEof => {
                        self.conn = None;
                        return Ok(0);
                    }
                    result => result?,
                };
                if line.is_empty() {
                    break;
                }
                size += line.len() + 2;
                if size > HEADER_LIMIT || !line.contains(&b':') {
                    return Err(invalid());
                }
            }
            self.release();
        }
        Ok(n)
    }
}

impl Read for Wire {
    fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
        self.read_payload(out).map_err(|e| {
            if !matches!(
                e.kind(),
                io::ErrorKind::TimedOut | io::ErrorKind::WouldBlock
            ) {
                return e;
            }
            let reason = if self.stall.is_some() && self.end.is_none_or(|t| t > Instant::now()) {
                "timeout: per read"
            } else if self.body_deadline {
                "timeout: receive body"
            } else {
                "timeout: global"
            };
            io::Error::new(io::ErrorKind::TimedOut, Error::Protocol(reason))
        })
    }
}

impl Wire {
    fn read_payload(&mut self, out: &mut [u8]) -> io::Result<usize> {
        if self.conn.is_none() || out.is_empty() {
            return Ok(0);
        }
        let left = match self.framing {
            Framing::Length(n) => n,
            Framing::Chunked { left: 0, .. } => {
                let n = self.chunk()?;
                if n == 0 {
                    return Ok(0);
                }
                n
            }
            Framing::Chunked { left, .. } => left,
            Framing::Close => u64::MAX,
        };
        let conn = self.conn.as_mut().unwrap();
        let cap = left.min(out.len() as u64) as usize;
        let n = if conn.start < conn.end {
            let n = cap.min(conn.end - conn.start);
            out[..n].copy_from_slice(&conn.buf[conn.start..conn.start + n]);
            conn.start += n;
            n
        } else {
            conn.timeout(self.end, self.stall)?;
            match conn.stream.read(&mut out[..cap]) {
                Err(e)
                    if matches!(
                        e.kind(),
                        io::ErrorKind::UnexpectedEof
                            | io::ErrorKind::ConnectionReset
                            | io::ErrorKind::ConnectionAborted
                    ) =>
                {
                    0
                }
                result => result?,
            }
        };
        if n == 0 {
            self.conn = None;
            if matches!(self.framing, Framing::Close) {
                return Ok(0);
            }
            return Err(eof());
        }
        let left = left - n as u64;
        match &mut self.framing {
            Framing::Length(remaining) => {
                *remaining = left;
                if left == 0 {
                    self.release();
                }
            }
            f @ Framing::Chunked { .. } => {
                *f = Framing::Chunked {
                    left,
                    separator: true,
                }
            }
            Framing::Close => {}
        }
        Ok(n)
    }
}

enum Source {
    Plain(Wire),
    Compressed(Wire),
    Decoder(Box<gzip::StreamReader<Wire>>),
    Empty,
    #[cfg(test)]
    Fixture(Box<dyn Read + Send + Sync>),
}
pub struct Body {
    source: Source,
    len: Option<u64>,
}
impl Read for Body {
    fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
        match &mut self.source {
            Source::Plain(w) => w.read(out),
            Source::Compressed(_) => {
                let Source::Compressed(w) = std::mem::replace(&mut self.source, Source::Empty)
                else {
                    unreachable!()
                };
                self.source = Source::Decoder(Box::new(gzip::StreamReader::new(w)));
                self.read(out)
            }
            Source::Decoder(reader) => {
                let n = reader.read(out)?;
                if n == 0 && !out.is_empty() {
                    let Source::Decoder(reader) =
                        std::mem::replace(&mut self.source, Source::Empty)
                    else {
                        unreachable!()
                    };
                    let mut wire = reader.into_inner();
                    // The gzip trailer can end exactly at a chunk boundary.
                    // Consume the HTTP terminator and trailers before pooling.
                    if wire.conn.is_some()
                        && matches!(wire.framing, Framing::Chunked { left: 0, .. })
                    {
                        wire.chunk()?;
                    }
                }
                Ok(n)
            }
            Source::Empty => Ok(0),
            #[cfg(test)]
            Source::Fixture(r) => r.read(out),
        }
    }
}

impl Body {
    pub fn content_length(&self) -> Option<u64> {
        self.len
    }
    pub fn as_reader(&mut self) -> &mut Self {
        self
    }
    pub fn into_reader(self) -> Self {
        self
    }

    pub fn limited(&mut self, limit: u64) -> Limited<'_> {
        Limited {
            body: self,
            limit,
            left: limit,
            failed: false,
        }
    }
    pub fn read_to_vec(&mut self) -> Result<Vec<u8>, Error> {
        self.read_limited(DEFAULT_LIMIT)
    }
    pub fn read_limited(&mut self, limit: u64) -> Result<Vec<u8>, Error> {
        // A complete compressed member in the input buffer needs no second
        // buffer, sliding window or streaming state.
        if let Source::Compressed(w) = &mut self.source
            && let Framing::Length(n) = w.framing
            && let Some(c) = &mut w.conn
            && n == (c.end - c.start) as u64
        {
            let bytes = gzip::read_prefix(
                &c.buf[c.start..c.end],
                limit.saturating_add(1).min(usize::MAX as u64) as usize,
            )?;
            c.start = c.end;
            w.release();
            self.source = Source::Empty;
            if bytes.len() as u64 > limit {
                return Err(Error::Limit(limit));
            }
            return Ok(bytes);
        }
        let mut bytes = Vec::with_capacity(self.len.unwrap_or(256).min(limit).min(65536) as usize);
        self.limited(limit).read_to_end(&mut bytes)?;
        Ok(bytes)
    }
    pub fn read_to_string(&mut self) -> Result<String, Error> {
        let mut bytes = self.read_to_vec()?;
        let mut i = 0;
        while let Err(e) = str::from_utf8(&bytes[i..]) {
            i += e.valid_up_to();
            let end = i + e.error_len().unwrap_or(bytes.len() - i);
            bytes[i..end].fill(b'?');
            i = end;
        }
        Ok(String::from_utf8(bytes).unwrap())
    }
}

pub struct Limited<'a> {
    body: &'a mut Body,
    limit: u64,
    left: u64,
    failed: bool,
}
impl Read for Limited<'_> {
    fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
        if out.is_empty() {
            return Ok(0);
        }
        if self.left == 0 {
            if !self.failed && self.body.read(&mut [0])? == 0 {
                return Ok(0);
            }
            self.failed = true;
            return Err(io::Error::other(Error::Limit(self.limit)));
        }
        let cap = self.left.min(out.len() as u64) as usize;
        let n = self.body.read(&mut out[..cap])?;
        self.left -= n as u64;
        Ok(n)
    }
}
