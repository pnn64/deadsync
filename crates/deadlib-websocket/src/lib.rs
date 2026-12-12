//! Blocking and nonblocking WebSocket client over a caller-owned byte stream.
//! TLS, endpoint selection and socket timeouts belong to the transport layer.
mod key;
#[cfg(test)]
mod tests;
mod upgrade;
mod write;

pub use key::accept_key;
use std::fmt;
use std::io::{self, Read, Write};

#[derive(Debug)]
pub enum Error {
    Io(io::Error),
    Transport(String),
    Protocol(&'static str),
    InvalidOpcode(u8),
    Utf8(String),
    TooLong {
        size: u64,
        limit: usize,
    },
    TooManyHeaders,
    HandshakeLimit,
    Http {
        status: u16,
        location: Option<String>,
    },
    ConnectionClosed,
    AlreadyClosed,
}

impl From<io::Error> for Error {
    fn from(e: io::Error) -> Self {
        Self::Io(e)
    }
}
impl From<std::str::Utf8Error> for Error {
    fn from(e: std::str::Utf8Error) -> Self {
        Self::Utf8(e.to_string())
    }
}
impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Transport(message) => f.write_str(message),
            Self::Io(e) => write!(f, "IO error: {e}"),
            Self::Protocol(message) => write!(f, "WebSocket protocol error: {message}"),
            Self::InvalidOpcode(op) => write!(
                f,
                "WebSocket protocol error: Encountered invalid opcode: {op}"
            ),
            Self::Utf8(message) => write!(f, "UTF-8 encoding error: {message}"),
            Self::TooLong { size, limit } => write!(
                f,
                "Space limit exceeded: Message too long: {size} > {limit}"
            ),
            Self::TooManyHeaders => f.write_str("Space limit exceeded: Too many headers"),
            Self::HandshakeLimit => f.write_str("Attack attempt detected"),
            Self::Http { status, .. } => write!(f, "HTTP error: {status}"),
            Self::ConnectionClosed => f.write_str("Connection closed normally"),
            Self::AlreadyClosed => f.write_str("Trying to work with closed connection"),
        }
    }
}
impl std::error::Error for Error {}

#[derive(Clone, Copy, Debug)]
pub struct Limits {
    pub frame: usize,
    pub message: usize,
}
impl Default for Limits {
    fn default() -> Self {
        Self {
            frame: 16 << 20,
            message: 64 << 20,
        }
    }
}

/// Payloads borrow the receive buffers until the next socket operation.
#[derive(Debug, PartialEq, Eq)]
pub enum Message<'a> {
    Text(&'a str),
    Binary(&'a [u8]),
    Ping(&'a [u8]),
    Pong(&'a [u8]),
    Close(Option<(u16, &'a str)>),
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum State {
    Open,
    SentClose,
    ReceivedClose,
    Ended,
}

pub struct WebSocket<S> {
    stream: S,
    limits: Limits,
    state: State,
    input: Vec<u8>,
    start: usize,
    end: usize,
    fragments: Vec<u8>,
    fragment_type: u8,
    validated: usize,
    tx: write::Writer,
}

impl<S> WebSocket<S> {
    pub fn from_upgraded(stream: S, limits: Limits) -> Self {
        Self {
            stream,
            limits,
            state: State::Open,
            input: vec![0; 8192],
            start: 0,
            end: 0,
            fragments: Vec::new(),
            fragment_type: 0,
            validated: 0,
            tx: write::Writer::new(),
        }
    }

    pub fn get_ref(&self) -> &S {
        &self.stream
    }
    pub fn get_mut(&mut self) -> &mut S {
        &mut self.stream
    }
}

impl<S: Read + Write> WebSocket<S> {
    /// Keep a partially read frame intact on timeout or WouldBlock. Compact
    /// only when the free tail cannot contain the remainder of this frame.
    fn require(&mut self, n: usize) -> Result<(), Error> {
        if self.end - self.start >= n {
            return Ok(());
        }
        if self.input.len() - self.start < n || self.start == self.end {
            self.input.copy_within(self.start..self.end, 0);
            self.end -= self.start;
            self.start = 0;
        }
        while self.end - self.start < n {
            if self.end == self.input.len() {
                self.input.resize(n, 0);
            }
            match self.stream.read(&mut self.input[self.end..]) {
                Ok(0) => {
                    let closed = self.state == State::ReceivedClose;
                    self.state = State::Ended;
                    return Err(if closed {
                        Error::ConnectionClosed
                    } else {
                        Error::Protocol("Connection reset without closing handshake")
                    });
                }
                Ok(len) => self.end += len,
                Err(e)
                    if e.kind() == io::ErrorKind::ConnectionReset
                        && self.state == State::ReceivedClose =>
                {
                    self.state = State::Ended;
                    return Err(Error::ConnectionClosed);
                }
                Err(e) => return Err(e.into()),
            }
        }
        Ok(())
    }

    fn header(&mut self) -> Result<(u8, usize, usize), Error> {
        self.require(2)?;
        let first = self.input[self.start];
        let second = self.input[self.start + 1];
        let extended = match second & 127 {
            126 => 2,
            127 => 8,
            _ => 0,
        };
        let header = 2 + extended + if second & 128 != 0 { 4 } else { 0 };
        self.require(header)?;
        let op = first & 15;
        if !matches!(op, 0..=2 | 8..=10) {
            return Err(Error::InvalidOpcode(op));
        }
        let ext = &self.input[self.start + 2..];
        let len = match extended {
            2 => u16::from_be_bytes([ext[0], ext[1]]) as u64,
            8 => u64::from_be_bytes(ext[..8].try_into().unwrap()),
            _ => (second & 127) as u64,
        };
        let limit = self.limits.frame.min(isize::MAX as usize - header);
        if len > limit as u64 {
            return Err(Error::TooLong { size: len, limit });
        }
        let total = header + len as usize;
        self.require(total)?;
        let payload = self.start + header;
        self.start += total;
        if self.state == State::ReceivedClose {
            return Err(Error::Protocol("Remote sent after having closed"));
        }
        if first & 112 != 0 {
            return Err(Error::Protocol("Reserved bits are non-zero"));
        }
        if second & 128 != 0 {
            return Err(Error::Protocol("Received a masked frame from server"));
        }
        Ok((first, payload, self.start))
    }

    pub fn read(&mut self) -> Result<Message<'_>, Error> {
        if self.state == State::Ended {
            return Err(Error::AlreadyClosed);
        }
        loop {
            if self.tx.auto_flush {
                match self.flush() {
                    Ok(()) => {}
                    Err(Error::Io(e)) if e.kind() == io::ErrorKind::WouldBlock => {}
                    Err(e) => return Err(e),
                }
            }
            let (flags, begin, end) = self.header()?;
            let fin = flags & 128 != 0;
            let op = flags & 15;
            if op >= 8 {
                let payload = &self.input[begin..end];
                if !fin {
                    return Err(Error::Protocol("Fragmented control frame"));
                }
                if payload.len() > 125 {
                    return Err(Error::Protocol(
                        "Control frame too big (payload must be 125 bytes or less)",
                    ));
                }
                match op {
                    9 => {
                        if self.state == State::Open {
                            self.tx.schedule(10, payload);
                        }
                        return Ok(Message::Ping(payload));
                    }
                    10 => return Ok(Message::Pong(payload)),
                    _ => {
                        let reply = self.state == State::Open;
                        let mut body = payload;
                        if body.len() == 1 {
                            return Err(Error::Protocol("Invalid close sequence"));
                        }
                        let close = if body.is_empty() {
                            None
                        } else {
                            let code = u16::from_be_bytes([body[0], body[1]]);
                            let reason = std::str::from_utf8(&body[2..])?;
                            if reply && !matches!(code, 1000..=1003 | 1007..=1013 | 3000..=4999) {
                                body = b"\x03\xeaProtocol violation";
                                Some((1002, "Protocol violation"))
                            } else {
                                Some((code, reason))
                            }
                        };
                        if reply {
                            self.tx.schedule(8, body);
                        }
                        self.state = State::ReceivedClose;
                        return Ok(Message::Close(close));
                    }
                }
            }
            if op == 0 && self.fragment_type == 0 {
                return Err(Error::Protocol("Continue frame but nothing to continue"));
            }
            if op != 0 && self.fragment_type != 0 {
                return Err(Error::Protocol(if op == 1 {
                    "While waiting for more fragments received: TEXT"
                } else {
                    "While waiting for more fragments received: BINARY"
                }));
            }
            let prior = if op == 0 { self.fragments.len() } else { 0 };
            let size = prior.saturating_add(end - begin);
            if size > self.limits.message {
                return Err(Error::TooLong {
                    size: size as u64,
                    limit: self.limits.message,
                });
            }
            if op != 0 && fin {
                let payload = &self.input[begin..end];
                return Ok(if op == 1 {
                    Message::Text(std::str::from_utf8(payload)?)
                } else {
                    Message::Binary(payload)
                });
            }
            if op != 0 {
                self.fragments.clear();
                self.validated = 0;
                self.fragment_type = op;
            }
            self.fragments.extend_from_slice(&self.input[begin..end]);
            if self.fragment_type == 1 {
                // A code point may span several frames. Recheck just its prefix
                // together with the new bytes, never the entire message so far.
                let tail = &self.fragments[self.validated..];
                match std::str::from_utf8(tail) {
                    Ok(_) => self.validated = size,
                    Err(e) if e.error_len().is_none() && !fin => self.validated += e.valid_up_to(),
                    Err(e) => return Err(fragment_error(tail, e)),
                }
            }
            if fin {
                let kind = std::mem::take(&mut self.fragment_type);
                return Ok(if kind == 1 {
                    // SAFETY: all bytes through the final fragment passed UTF-8 validation.
                    Message::Text(unsafe { std::str::from_utf8_unchecked(&self.fragments) })
                } else {
                    Message::Binary(&self.fragments)
                });
            }
        }
    }
}

#[cold]
fn fragment_error(bytes: &[u8], e: std::str::Utf8Error) -> Error {
    let rest = &bytes[e.valid_up_to()..];
    match e.error_len() {
        Some(n) => Error::Utf8(String::from_utf8_lossy(&rest[..n]).into_owned()),
        None => {
            let mut buffer = [0; 4];
            buffer[..rest.len()].copy_from_slice(rest);
            Error::Utf8(format!(
                "incomplete string: Incomplete {{ buffer: {buffer:?}, buffer_len: {} }}",
                rest.len()
            ))
        }
    }
}
