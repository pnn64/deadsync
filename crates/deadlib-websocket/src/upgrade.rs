use super::{Error, Limits, WebSocket, key};
use std::io::{Read, Write};

impl<S: Read + Write> WebSocket<S> {
    /// Upgrade a connected blocking stream. Keep any frames read alongside
    /// the HTTP response, including a partial first frame.
    pub fn client(stream: S, host: &str, path: &str, limits: Limits) -> Result<Self, Error> {
        if host.is_empty()
            || !path.starts_with('/')
            || host
                .bytes()
                .chain(path.bytes())
                .any(|b| !b.is_ascii_graphic())
        {
            return Err(Error::Protocol("Invalid WebSocket request target"));
        }
        let nonce = key::nonce()?;
        let mut ws = Self::from_upgraded(stream, limits);
        let required = host.len() + path.len() + 192;
        if required > ws.input.len() {
            ws.input.resize(required, 0);
        }
        let mut request = std::io::Cursor::new(&mut ws.input[..]);
        write!(
            request,
            "GET {path} HTTP/1.1\r\nHost: {host}\r\nConnection: Upgrade\r\nUpgrade: websocket\r\nSec-WebSocket-Version: 13\r\nSec-WebSocket-Key: "
        )?;
        request.write_all(&nonce)?;
        request.write_all(b"\r\n\r\n")?;
        let n = request.position() as usize;
        ws.stream.write_all(&ws.input[..n])?;
        ws.stream.flush()?;
        let mut packets = 0;
        let mut scan = 0;
        loop {
            if ws.end == ws.input.len() {
                if ws.end >= 65536 {
                    return Err(Error::HandshakeLimit);
                }
                ws.input.resize((ws.end * 2).min(65536), 0);
            }
            let n = ws.stream.read(&mut ws.input[ws.end..])?;
            if n == 0 {
                return Err(Error::Protocol("Handshake not finished"));
            }
            ws.end += n;
            packets += 1;
            if ws.end > 65536 || packets > 512 || (packets > 64 && packets * 128 > ws.end) {
                return Err(Error::HandshakeLimit);
            }
            while scan < ws.end {
                let b = ws.input[scan];
                scan += 1;
                if b == b'\n'
                    && (ws.input[..scan].ends_with(b"\n\r\n")
                        || ws.input[..scan].ends_with(b"\n\n"))
                {
                    validate(&ws.input[..scan], &nonce)?;
                    ws.start = scan;
                    return Ok(ws);
                }
            }
        }
    }
}

fn validate(raw: &[u8], nonce: &[u8; 24]) -> Result<(), Error> {
    let mut lines = raw
        .split(|&b| b == b'\n')
        .map(|l| l.strip_suffix(b"\r").unwrap_or(l))
        .skip_while(|l| l.is_empty());
    let line = lines
        .next()
        .ok_or(Error::Protocol("Handshake not finished"))?;
    if line.starts_with(b"HTTP/1.0 ") {
        return Err(Error::Protocol("HTTP version must be 1.1 or higher"));
    }
    let status = line
        .strip_prefix(b"HTTP/1.1 ")
        .ok_or(Error::Protocol("httparse error: invalid HTTP version"))?;
    let code = status.split(|&b| b == b' ').next().unwrap();
    let status = std::str::from_utf8(code)
        .ok()
        .filter(|s| s.len() == 3 && s.bytes().all(|v| v.is_ascii_digit()))
        .and_then(|s| s.parse::<u16>().ok())
        .filter(|&v| v >= 100)
        .ok_or(Error::Protocol("httparse error: invalid response status"))?;
    let mut upgrade = None;
    let mut connection = None;
    let mut accept = None;
    let mut location = None;
    let mut protocol = false;
    for (i, line) in lines.enumerate() {
        if line.is_empty() {
            break;
        }
        if i >= 124 {
            return Err(Error::TooManyHeaders);
        }
        let sep = line
            .iter()
            .position(|&b| b == b':')
            .ok_or(Error::Protocol("httparse error: invalid header name"))?;
        let name = &line[..sep];
        let value = &line[sep + 1..];
        if name.is_empty()
            || !name
                .iter()
                .all(|b| b.is_ascii_alphanumeric() || b"!#$%&'*+-.^_|~\x60".contains(b))
        {
            return Err(Error::Protocol("httparse error: invalid header name"));
        }
        if value.iter().any(|b| (*b < 32 && *b != b'\t') || *b == 127) {
            return Err(Error::Protocol("httparse error: invalid header value"));
        }
        let value = value.trim_ascii();
        if name.eq_ignore_ascii_case(b"upgrade") {
            upgrade.get_or_insert(value);
        } else if name.eq_ignore_ascii_case(b"connection") {
            connection.get_or_insert(value);
        } else if name.eq_ignore_ascii_case(b"sec-websocket-accept") {
            accept.get_or_insert(value);
        } else if name.eq_ignore_ascii_case(b"sec-websocket-protocol") {
            protocol = true;
        } else if name.eq_ignore_ascii_case(b"location") {
            location.get_or_insert(value);
        }
    }
    if status != 101 {
        return Err(Error::Http {
            status,
            location: location
                .and_then(|s| std::str::from_utf8(s).ok())
                .map(str::to_owned),
        });
    }
    if !upgrade.is_some_and(|s| s.eq_ignore_ascii_case(b"websocket")) {
        return Err(Error::Protocol("No \"Upgrade: websocket\" header"));
    }
    if !connection.is_some_and(|s| s.eq_ignore_ascii_case(b"upgrade")) {
        return Err(Error::Protocol("No \"Connection: upgrade\" header"));
    }
    if accept != Some(key::accept_key(nonce).as_slice()) {
        return Err(Error::Protocol(
            "Key mismatch in \"Sec-WebSocket-Accept\" header",
        ));
    }
    if protocol {
        return Err(Error::Protocol(
            "SubProtocol error: Server sent a subprotocol but none was requested",
        ));
    }
    Ok(())
}
