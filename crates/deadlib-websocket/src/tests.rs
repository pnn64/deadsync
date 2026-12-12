use super::*;
use std::collections::VecDeque;

#[derive(Default)]
struct Pipe {
    incoming: VecDeque<u8>,
    written: Vec<u8>,
    budget: Option<usize>,
    eof: bool,
}
impl Read for Pipe {
    fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
        if self.incoming.is_empty() && !self.eof {
            return Err(io::ErrorKind::WouldBlock.into());
        }
        self.incoming.read(out)
    }
}
impl Write for Pipe {
    fn write(&mut self, data: &[u8]) -> io::Result<usize> {
        let n = match &mut self.budget {
            Some(0) => return Err(io::ErrorKind::WouldBlock.into()),
            Some(left) => {
                let n = (*left).min(data.len());
                *left -= n;
                n
            }
            None => data.len(),
        };
        self.written.extend_from_slice(&data[..n]);
        Ok(n)
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

fn ws(input: &[u8]) -> WebSocket<Pipe> {
    WebSocket::from_upgraded(
        Pipe {
            incoming: input.iter().copied().collect(),
            ..Pipe::default()
        },
        Limits::default(),
    )
}

fn blocked<T>(result: Result<T, Error>) {
    assert!(matches!(result,Err(Error::Io(e)) if e.kind()==io::ErrorKind::WouldBlock));
}

fn unmask(frame: &[u8]) -> Vec<u8> {
    assert_eq!(frame[1] & 128, 128);
    assert_eq!(frame.len(), 6 + usize::from(frame[1] & 127));
    frame[6..]
        .iter()
        .enumerate()
        .map(|(i, b)| b ^ frame[2 + i % 4])
        .collect()
}

#[test]
fn rfc_accept_key() {
    assert_eq!(
        &accept_key(b"dGhlIHNhbXBsZSBub25jZQ=="),
        b"s3pPLMBiTxaQ9kYGzzhZRbK+xOo="
    );
}

#[test]
fn bytewise_delivery_survives_would_block_inside_header_and_payload() {
    let mut socket = ws(&[]);
    let mut wire = vec![0x81, 126, 0, 126];
    wire.extend_from_slice(&[b'x'; 126]);
    for b in wire {
        blocked(socket.read());
        socket.get_mut().incoming.push_back(b);
    }
    assert_eq!(socket.read().unwrap(), Message::Text(&"x".repeat(126)));
    blocked(socket.read());
}

#[test]
fn split_text_and_interleaved_ping_keep_utf8_state() {
    let mut socket = ws(b"\x01\x01\xe2\x89\x03abc\x00\x01\x82\x80\x01\xac");
    assert_eq!(socket.read().unwrap(), Message::Ping(b"abc"));
    assert!(socket.get_ref().written.is_empty());
    assert_eq!(socket.read().unwrap(), Message::Text("\u{20ac}"));
    let bytes = &socket.get_ref().written;
    assert_eq!(bytes[0], 0x8a);
    assert_eq!(unmask(bytes), b"abc");
}

#[test]
fn partial_writes_retain_exactly_the_unsent_bytes() {
    let mut socket = ws(&[]);
    socket.get_mut().budget = Some(3);
    blocked(socket.send_text("first"));
    blocked(socket.send_text("second"));
    assert_eq!(socket.get_ref().written.len(), 3);
    socket.get_mut().budget = None;
    socket.flush().unwrap();
    socket.flush().unwrap();
    let wire = &socket.get_ref().written;
    assert_eq!(unmask(&wire[..11]), b"first");
    assert_eq!(unmask(&wire[11..]), b"second");
}

#[test]
fn automatic_reply_retries_without_starving_input() {
    let mut socket = ws(b"\x89\x01p\x81\x02ok");
    socket.get_mut().budget = Some(1);
    assert_eq!(socket.read().unwrap(), Message::Ping(b"p"));
    assert_eq!(socket.read().unwrap(), Message::Text("ok"));
    socket.get_mut().budget = None;
    blocked(socket.read());
    assert_eq!(unmask(&socket.get_ref().written), b"p");
}

#[test]
fn frame_and_aggregate_limits_are_distinct() {
    let mut socket = ws(&[0x82, 127, 0, 0, 0, 0, 0, 1, 0, 1]);
    socket.limits = Limits {
        frame: 65536,
        message: 65536,
    };
    assert!(matches!(
        socket.read(),
        Err(Error::TooLong {
            size: 65537,
            limit: 65536
        })
    ));
    let mut socket = ws(b"\x02\x03abc\x80\x03def");
    socket.limits = Limits {
        frame: 3,
        message: 5,
    };
    assert!(matches!(
        socket.read(),
        Err(Error::TooLong { size: 6, limit: 5 })
    ));
    let mut socket = ws(b"\x02\x03abc\x80\x02de");
    socket.limits = Limits {
        frame: 3,
        message: 5,
    };
    assert_eq!(socket.read().unwrap(), Message::Binary(b"abcde"));
}

#[test]
fn valid_close_echoes_once_and_distinguishes_clean_eof() {
    let mut socket = ws(b"\x88\x05\x03\xe8bye");
    assert_eq!(socket.read().unwrap(), Message::Close(Some((1000, "bye"))));
    socket.close().unwrap();
    socket.close().unwrap();
    assert_eq!(unmask(&socket.get_ref().written), b"\x03\xe8bye");
    assert!(matches!(socket.send_text("late"), Err(Error::Protocol(_))));
    socket.get_mut().eof = true;
    assert!(matches!(socket.read(), Err(Error::ConnectionClosed)));
    assert!(matches!(socket.read(), Err(Error::AlreadyClosed)));
    let mut socket = ws(&[]);
    socket.get_mut().eof = true;
    assert!(matches!(
        socket.read(),
        Err(Error::Protocol(
            "Connection reset without closing handshake"
        ))
    ));
}

#[test]
fn close_after_local_shutdown_is_an_acknowledgement() {
    let mut socket = ws(b"\x89\x01p\x88\x00");
    socket.close().unwrap();
    assert_eq!(socket.read().unwrap(), Message::Ping(b"p"));
    assert_eq!(socket.read().unwrap(), Message::Close(None));
    socket.flush().unwrap();
    assert_eq!(socket.get_ref().written.len(), 6);
}

#[test]
fn invalid_controls_and_fragment_sequences_are_rejected() {
    for input in [
        &b"\x81\x80abcd"[..],
        b"\x09\x00",
        b"\xc1\x00",
        b"\x88\x01x",
        b"\x80\x00",
        b"\x01\x01x\x81\x01y",
        b"\x83\x00",
    ] {
        assert!(matches!(
            ws(input).read(),
            Err(Error::Protocol(_) | Error::InvalidOpcode(_))
        ));
    }
    for raw in [
        &b"\x81\x01\xff"[..],
        b"\x01\x01\xe2\x80\x01\x82",
        b"\x88\x03\x03\xe8\xff",
    ] {
        assert!(matches!(ws(raw).read(), Err(Error::Utf8(_))));
    }
}

#[test]
fn successive_frames_get_independent_mask_bytes() {
    let mut socket = ws(&[]);
    for _ in 0..513 {
        socket.ping().unwrap();
    }
    let wire = &socket.get_ref().written;
    assert_eq!(wire.len(), 513 * 6);
    assert!(
        wire.as_chunks::<6>()
            .0
            .iter()
            .all(|f| f[..2] == [0x89, 0x80])
    );
    assert_ne!(&wire[..6 * 256], &wire[6 * 256..6 * 512]);
}

#[test]
fn rejects_bad_upgrade_and_excess_headers() {
    fn failure(response: &[u8]) -> Error {
        let pipe = Pipe {
            incoming: response.iter().copied().collect(),
            eof: true,
            ..Pipe::default()
        };
        WebSocket::client(pipe, "localhost", "/", Limits::default())
            .err()
            .unwrap()
    }
    assert!(matches!(failure(b"HTTP/1.1 101 Switching Protocols\r\nConnection: Upgrade\r\nUpgrade: websocket\r\nSec-WebSocket-Accept: forged\r\n\r\n"),Error::Protocol("Key mismatch in \"Sec-WebSocket-Accept\" header")));
    let response = format!(
        "HTTP/1.1 101 Switching Protocols\r\n{}\r\n",
        "X: y\r\n".repeat(125)
    );
    assert!(matches!(
        failure(response.as_bytes()),
        Error::TooManyHeaders
    ));
    assert!(matches!(failure(&[b'x'; 65537]), Error::HandshakeLimit));
}
