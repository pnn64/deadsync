//! Warm, persistent loopback connections. Each peer accepts exactly one
//! socket. Any accidental reconnect fails instead of changing the workload.
use super::*;
use checks::{agent, head, reply, upgrade_response};
use deadlib_net::websocket::{Limits, Message, WebSocket};

const BATCH: usize = 32;

fn pooled_http(label: &str, ca: &'static [u8], config: &Arc<ServerConfig>) {
    thread::scope(|scope| {
        let start = |local| {
            let (listener, addr) = listen();
            scope.spawn(move || {
                let mut s = tls(socket(listener.accept().unwrap().0), config);
                drop(listener);
                loop {
                    let request = head(&mut s);
                    if request.starts_with("GET /end HTTP/1.1\r\n") {
                        reply(
                            &mut s,
                            b"HTTP/1.1 200 OK\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
                        );
                        break;
                    }
                    assert!(request.starts_with("GET /poll HTTP/1.1\r\n"));
                    reply(
                        &mut s,
                        b"HTTP/1.1 200 OK\r\nContent-Length: 11\r\n\r\n{\"ok\":true}",
                    );
                }
            });
            let client = agent(ca, local);
            let url = format!("https://{addr}/poll");
            let end = format!("https://{addr}/end");
            move |stop| {
                let bytes = client(if stop { &end } else { &url });
                if stop {
                    assert!(bytes.is_empty())
                } else {
                    assert_eq!(bytes, br#"{"ok":true}"#)
                }
            }
        };
        let old = start(false);
        let new = start(true);
        old(false);
        new(false);
        counter::compare(label, BATCH, || old(false), || new(false));
        old(true);
        new(true);
    });
}

const PING: &str = "PING :tmi.twitch.tv\r\n";
const PONG: &str = "PONG :tmi.twitch.tv\r\n";

fn chat_peer(mut s: impl Read + Write) {
    let response = upgrade_response(&mut s);
    reply(&mut s, response.as_bytes());
    // Server text frames are unmasked. The client must mask each reply.
    let mut ping = [0u8; 2 + PING.len()];
    ping[..2].copy_from_slice(&[0x81, PING.len() as u8]);
    ping[2..].copy_from_slice(PING.as_bytes());
    reply(&mut s, &ping);
    loop {
        let mut header = [0; 6];
        s.read_exact(&mut header).unwrap();
        if header[..2] == [0x88, 0x80] {
            break;
        }
        assert_eq!(header[..2], [0x81, 0x80 | PONG.len() as u8]);
        let mut body = [0; PONG.len()];
        s.read_exact(&mut body).unwrap();
        for (i, b) in body.iter_mut().enumerate() {
            *b ^= header[2 + i % 4];
        }
        assert_eq!(&body, PONG.as_bytes());
        reply(&mut s, &ping);
    }
}

fn chat_round_trip(ws: &mut WebSocket<impl Read + Write>) {
    ws.send_text(PONG).unwrap();
    assert_eq!(ws.read().unwrap(), Message::Text(PING));
}

fn chat(label: &str, ca: &'static [u8], config: &Arc<ServerConfig>) {
    thread::scope(|scope| {
        let start = || {
            let (listener, addr) = listen();
            scope.spawn(move || chat_peer(tls(socket(listener.accept().unwrap().0), config)));
            dial(addr)
        };
        let url = "wss://localhost/socket?mode=1";
        let mut a = reference_net::websocket::client_with_tls_config(
            url,
            start(),
            Limits::default(),
            checks::reference_config(ca),
        )
        .unwrap();
        let mut b = deadlib_net::websocket::client_with_tls_config(
            url,
            start(),
            Limits::default(),
            Candidate::new(Some(ca), true).0,
        )
        .unwrap();
        assert_eq!(a.read().unwrap(), Message::Text(PING));
        assert_eq!(b.read().unwrap(), Message::Text(PING));
        counter::compare(
            label,
            BATCH,
            || chat_round_trip(&mut a),
            || chat_round_trip(&mut b),
        );
        a.close().unwrap();
        b.close().unwrap();
    });
}

pub(super) fn run(name: &str, ca: &'static [u8], config: &Arc<ServerConfig>) {
    pooled_http(&format!("{name}_https"), ca, config);
    chat(&format!("{name}_wss"), ca, config);
}
