#[cfg(feature = "allocations")]
mod allocations;
#[cfg(feature = "allocations")]
use allocations::compare;
#[cfg(not(feature = "allocations"))]
mod cycles;
#[cfg(not(feature = "allocations"))]
use cycles::compare;
#[cfg(not(feature = "baseline"))]
use deadlib_websocket::{Limits, Message, WebSocket as New};
use std::{
    hint::black_box,
    io::{self, Read, Write},
};
use tungstenite::{Message as Prior, WebSocket as Old, protocol::Role};

#[derive(Default, Debug)]
struct Stream {
    input: Vec<u8>,
    start: usize,
    chunk: usize,
    repeat: bool,
    upgrade: bool,
    output: Vec<u8>,
}
impl Stream {
    fn new(input: Vec<u8>, chunk: usize) -> Self {
        Self {
            input,
            chunk,
            repeat: true,
            ..Default::default()
        }
    }
}
impl Read for Stream {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if self.repeat && self.start == self.input.len() {
            self.start = 0;
        }
        let n = buf.len().min(self.chunk).min(self.input.len() - self.start);
        if n == 0 {
            return Err(io::ErrorKind::WouldBlock.into());
        }
        buf[..n].copy_from_slice(&self.input[self.start..][..n]);
        self.start += n;
        Ok(n)
    }
}
impl Write for Stream {
    fn write(&mut self, b: &[u8]) -> io::Result<usize> {
        black_box(b);
        if self.upgrade {
            let req = std::str::from_utf8(b).unwrap();
            let key = req
                .split("Sec-WebSocket-Key: ")
                .nth(1)
                .unwrap()
                .split("\r\n")
                .next()
                .unwrap();
            let accept = tungstenite::handshake::derive_accept_key(key.as_bytes());
            self.input.extend_from_slice(b"HTTP/1.1 101 Switching Protocols\r\nConnection: Upgrade\r\nUpgrade: websocket\r\nSec-WebSocket-Accept: ");
            self.input.extend_from_slice(accept.as_bytes());
            self.input.extend_from_slice(b"\r\n\r\n");
        } else if !self.repeat {
            self.output.extend_from_slice(b);
        }
        Ok(b.len())
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}
fn frame(op: u8, b: &[u8]) -> Vec<u8> {
    let mut v = vec![op];
    match b.len() {
        n @ 0..=125 => v.push(n as u8),
        n @ 126..=65535 => {
            v.push(126);
            v.extend_from_slice(&(n as u16).to_be_bytes());
        }
        n => {
            v.push(127);
            v.extend_from_slice(&(n as u64).to_be_bytes());
        }
    }
    v.extend_from_slice(b);
    v
}
fn old(s: Stream) -> Old<Stream> {
    Old::from_raw_socket(s, Role::Client, None)
}
#[cfg(not(feature = "baseline"))]
fn new(s: Stream) -> New<Stream> {
    New::from_upgraded(s, Limits::default())
}
#[cfg(feature = "baseline")]
use old as new;
fn old_read(socket: &mut Old<Stream>, owned: bool) {
    match socket.read() {
        Ok(Prior::Text(s)) if owned => {
            black_box(s.to_string());
        }
        Ok(Prior::Text(s)) => {
            black_box(s.as_str());
        }
        Ok(Prior::Ping(b)) => {
            black_box(&b[..]);
            socket.flush().unwrap();
        }
        Err(tungstenite::Error::Io(e)) if e.kind() == io::ErrorKind::WouldBlock => {
            black_box(e);
        }
        _ => panic!(),
    }
}
#[cfg(feature = "baseline")]
use old_read as new_read;
#[cfg(not(feature = "baseline"))]
fn new_read(socket: &mut New<Stream>, owned: bool) {
    match socket.read() {
        Ok(Message::Text(s)) if owned => {
            black_box(s.to_string());
        }
        Ok(Message::Text(s)) => {
            black_box(s);
        }
        Ok(Message::Ping(b)) => {
            black_box(b);
            socket.flush().unwrap();
        }
        Err(deadlib_websocket::Error::Io(e)) if e.kind() == io::ErrorKind::WouldBlock => {
            black_box(e);
        }
        _ => panic!(),
    }
}
fn old_send(socket: &mut Old<Stream>, text: Option<&str>) {
    let msg = match text {
        Some(s) => Prior::Text(s.to_owned().into()),
        None => Prior::Ping(Default::default()),
    };
    socket.send(msg).unwrap();
}
#[cfg(feature = "baseline")]
use old_send as new_send;
#[cfg(not(feature = "baseline"))]
fn new_send(socket: &mut New<Stream>, text: Option<&str>) {
    match text {
        Some(s) => socket.send_text(&s.to_owned()),
        None => socket.ping(),
    }
    .unwrap();
}
fn old_upgrade() {
    black_box(
        tungstenite::client(
            "ws://localhost:1337/",
            Stream {
                upgrade: true,
                chunk: 4096,
                ..Default::default()
            },
        )
        .unwrap(),
    );
}
#[cfg(feature = "baseline")]
use old_upgrade as new_upgrade;
#[cfg(not(feature = "baseline"))]
fn new_upgrade() {
    black_box(
        New::client(
            Stream {
                upgrade: true,
                chunk: 4096,
                ..Default::default()
            },
            "localhost:1337",
            "/",
            Limits::default(),
        )
        .unwrap(),
    );
}

fn main() {
    #[cfg(feature = "allocations")]
    println!("label,side,n,calls,bytes,reallocs,growth,live,peak");
    #[cfg(not(feature = "allocations"))]
    println!("label,pair,n,old_cycles,new_cycles,old_ns,new_ns");
    #[cfg(not(feature = "baseline"))]
    check();
    let irc = b"@display-name=Guest;id=1 :guest!guest@guest.tmi.twitch.tv PRIVMSG #room :hello\r\n";
    let lobby = r#"{"event":"lobbyState","players":["Alice","Bob"],"status":"ready"}"#.repeat(16);
    let qr = br#"{"event":"consumed","username":"player","side":1,"apiKey":"fixture"}"#;
    let large = "w".repeat(65536);
    let fragments = [
        frame(1, &irc[..31]),
        frame(0, &irc[31..54]),
        frame(128, &irc[54..]),
    ]
    .concat();
    compare("upgrade", 1000, old_upgrade, new_upgrade);
    for (name, data, chunk, owned, n) in [
        ("idle", Vec::new(), 0, false, 4000),
        ("irc", frame(129, irc), 4096, false, 6000),
        ("burst", frame(129, irc).repeat(32), 4096, false, 40000),
        ("qr", frame(129, qr), 4096, false, 6000),
        ("lobby", frame(129, lobby.as_bytes()), 4096, true, 4000),
        ("split", frame(129, irc), 7, false, 1000),
        ("fragments", fragments, 4096, false, 4000),
        ("pong", frame(137, b"ping"), 4096, false, 4000),
        ("read64k", frame(129, large.as_bytes()), 16384, false, 500),
    ] {
        let mut a = old(Stream::new(data.clone(), chunk));
        let mut b = new(Stream::new(data, chunk));
        compare(
            name,
            n,
            || old_read(&mut a, owned),
            || new_read(&mut b, owned),
        );
    }
    for (name, text, n) in [
        ("ping", None, 30000),
        ("command", Some("JOIN #room\r\n"), 30000),
        ("update", Some(lobby.as_str()), 4000),
        ("send64k", Some(large.as_str()), 500),
    ] {
        let mut a = old(Stream::new(Vec::new(), 0));
        let mut b = new(Stream::new(Vec::new(), 0));
        compare(
            name,
            n,
            || old_send(&mut a, black_box(text)),
            || new_send(&mut b, black_box(text)),
        );
    }
}

#[cfg(not(feature = "baseline"))]
fn unmask(mut data: &[u8]) -> Vec<(u8, Vec<u8>)> {
    let mut frames = Vec::new();
    while !data.is_empty() {
        let op = data[0];
        assert_ne!(data[1] & 128, 0);
        let (header, len) = match data[1] & 127 {
            126 => (
                4,
                u16::from_be_bytes(data[2..4].try_into().unwrap()) as usize,
            ),
            127 => (
                10,
                u64::from_be_bytes(data[2..10].try_into().unwrap()) as usize,
            ),
            n => (2, n as usize),
        };
        let mask = &data[header..header + 4];
        let body = &data[header + 4..][..len];
        frames.push((
            op,
            body.iter()
                .enumerate()
                .map(|(i, b)| b ^ mask[i % 4])
                .collect(),
        ));
        data = &data[header + 4 + len..];
    }
    frames
}

#[cfg(not(feature = "baseline"))]
fn check() {
    for headers in [
        "HTTP/1.1 101 Switching Protocols\r\n\r\n",
        "HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\n\r\n",
        "HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Accept: bad\r\n\r\n",
        "HTTP/1.0 101 Switching Protocols\r\n\r\n",
    ] {
        let io = || Stream {
            input: headers.as_bytes().to_vec(),
            chunk: 4096,
            ..Default::default()
        };
        let a = tungstenite::client("ws://localhost:1337/", io())
            .err()
            .unwrap()
            .to_string();
        let b = New::client(io(), "localhost:1337", "/", Limits::default())
            .err()
            .unwrap()
            .to_string();
        assert_eq!(a, b);
    }
    for i in 0..=255u8 {
        let nonce = [i; 24];
        assert_eq!(
            tungstenite::handshake::derive_accept_key(&nonce).as_bytes(),
            deadlib_websocket::accept_key(&nonce)
        );
    }
    for size in [
        0, 1, 2, 3, 4, 7, 8, 15, 16, 63, 64, 125, 126, 127, 255, 256, 1024, 8192, 65535, 65536,
    ] {
        let data = "x".repeat(size);
        let mut a = old(Stream::default());
        let mut b = new(Stream::default());
        old_send(&mut a, Some(&data));
        new_send(&mut b, Some(&data));
        old_send(&mut a, None);
        new_send(&mut b, None);
        a.close(None).unwrap();
        b.close().unwrap();
        assert_eq!(unmask(&a.get_ref().output), unmask(&b.get_ref().output));
        for op in [129, 130] {
            check_input(frame(op, data.as_bytes()), 257);
        }
    }
    for op in 0..=255 {
        check_input(frame(op, b"test"), 1);
    }
    for raw in [
        [frame(1, b"\xe2"), frame(128, b"\x82")].concat(),
        [frame(1, b"\xe2"), frame(128, b"x")].concat(),
        [frame(1, b"\xff"), frame(128, b"x")].concat(),
        vec![0x81, 0x80, 1, 2, 3, 4],
        frame(129, b"\xff"),
        frame(137, &[1; 126]),
        frame(136, b"x"),
        frame(136, b"\x03\xe8bye"),
        frame(136, b"\x03\xed"),
        frame(136, b"\x03\xe8\xff"),
        vec![130, 127, 0, 0, 0, 0, 1, 0, 0, 1],
        [frame(1, b"a"), frame(129, b"b")].concat(),
        [
            frame(1, b"\xe2"),
            frame(137, b"abc"),
            frame(0, b"\x82"),
            frame(128, b"\xac"),
        ]
        .concat(),
        [frame(2, b"a"), frame(138, b""), frame(128, b"b")].concat(),
    ] {
        for chunk in [1, 2, 7, 8192] {
            check_input(raw.clone(), chunk);
        }
    }
}

#[cfg(not(feature = "baseline"))]
fn check_input(input: Vec<u8>, chunk: usize) {
    let stream = || Stream {
        input: input.clone(),
        chunk,
        ..Default::default()
    };
    let mut a = old(stream());
    let mut b = new(stream());
    for _ in 0..4 {
        let aa = a
            .read()
            .map(|msg| match msg {
                Prior::Text(s) => (1, s.as_bytes().to_vec()),
                Prior::Binary(s) => (2, s.to_vec()),
                Prior::Ping(s) => (9, s.to_vec()),
                Prior::Pong(s) => (10, s.to_vec()),
                Prior::Close(s) => (
                    8,
                    s.map(|c| {
                        [
                            u16::from(c.code).to_be_bytes().as_slice(),
                            c.reason.as_bytes(),
                        ]
                        .concat()
                    })
                    .unwrap_or_default(),
                ),
                _ => unreachable!(),
            })
            .map_err(|e| e.to_string());
        let bb = b
            .read()
            .map(|msg| match msg {
                Message::Text(s) => (1, s.as_bytes().to_vec()),
                Message::Binary(s) => (2, s.to_vec()),
                Message::Ping(s) => (9, s.to_vec()),
                Message::Pong(s) => (10, s.to_vec()),
                Message::Close(s) => (
                    8,
                    s.map(|(code, s)| [code.to_be_bytes().as_slice(), s.as_bytes()].concat())
                        .unwrap_or_default(),
                ),
            })
            .map_err(|e| e.to_string());
        assert_eq!(aa, bb, "header {:?}", &input[..input.len().min(12)]);
        if aa.is_err() {
            break;
        }
    }
    assert_eq!(unmask(&a.get_ref().output), unmask(&b.get_ref().output));
}
