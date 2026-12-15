//! Exercise application I/O while the peer's handshake is only partly available.
use super::*;
pub(super) mod flight;
use std::io::{
    self,
    ErrorKind::{TimedOut, WouldBlock},
};

struct Pauses {
    tcp: TcpStream,
    remaining: usize,
    stops: u8,
    finish: bool,
}

impl Write for Pauses {
    fn write(&mut self, data: &[u8]) -> io::Result<usize> {
        self.tcp.write(data)
    }
    fn flush(&mut self) -> io::Result<()> {
        self.tcp.flush()
    }
}
impl Read for Pauses {
    fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
        if self.stops == 0 {
            return self.tcp.read(out);
        }
        if self.remaining == 0 {
            self.stops -= 1;
            return Err(if self.finish || self.stops % 2 == 1 {
                WouldBlock
            } else {
                self.remaining = 1;
                TimedOut
            }
            .into());
        }
        let n = self.remaining.min(out.len());
        let n = self.tcp.read(&mut out[..n])?;
        self.remaining -= n;
        Ok(n)
    }
}

pub(super) fn attempt(client: &impl Client, addr: SocketAddr, split: usize, write: bool) {
    let io = Pauses {
        tcp: dial(addr),
        remaining: split,
        stops: 2,
        finish: false,
    };
    let mut s = client.open("localhost", io).unwrap();
    if split == 0 {
        for kind in [WouldBlock, TimedOut] {
            let result = if write {
                s.write(b"p")
            } else {
                s.read(&mut [0])
            };
            assert_eq!(result.unwrap_err().kind(), kind);
        }
        s.write_all(b"p").unwrap();
    } else if write {
        assert_eq!(s.write(b"p").unwrap(), 1);
    } else {
        assert_eq!(s.read(&mut [0]).unwrap_err().kind(), TimedOut);
        s.write_all(b"p").unwrap();
    }
    s.flush().unwrap();
    let mut reply = [0];
    s.read_exact(&mut reply).unwrap();
    assert_eq!(reply, *b"r");
}

fn queued(client: &impl Client, cfg: &Arc<ServerConfig>, sizes: &[usize]) {
    const LIMIT: usize = 65536;
    let message: Vec<_> = (0..LIMIT + 1).map(|i| (i % 251) as u8).collect();
    let expected = sizes.iter().sum::<usize>().min(LIMIT);
    checks::exchange(
        |tcp| {
            let mut server = tls(tcp, cfg);
            let mut buf = vec![0; expected + 1];
            server.read_exact(&mut buf).unwrap();
            assert_eq!(&buf[..expected], &message[..expected]);
            assert_eq!(buf[expected], 255);
            checks::reply(&mut server, b"r");
        },
        |addr| {
            let io = Pauses {
                tcp: dial(addr),
                remaining: 3,
                stops: 2 * sizes.len() as u8,
                finish: false,
            };
            let mut s = client.open("localhost", io).unwrap();
            let mut offset = 0;
            for &n in sizes {
                let accepted = s.write(&message[offset..offset + n]).unwrap();
                assert_eq!(accepted, n.min(LIMIT - offset));
                offset += accepted;
            }
            // A later write must deliver all queued records before its own byte.
            checks::reply(&mut s, &[255]);
            let mut b = [0];
            s.read_exact(&mut b).unwrap();
            assert_eq!(b, *b"r");
        },
    );
}

fn reject(client: &impl Client, cfg: &Arc<ServerConfig>, finish: bool) -> (io::ErrorKind, String) {
    checks::exchange(
        |tcp| {
            let mut server = tls(tcp, cfg);
            assert!(server.read(&mut [0]).is_err());
        },
        |addr| {
            let io = Pauses {
                tcp: dial(addr),
                remaining: 3,
                stops: if finish { 1 } else { 2 },
                finish,
            };
            let mut s = client.open("localhost", io).unwrap();
            assert_eq!(s.write(b"p").unwrap(), 1);
            let err = s.flush().unwrap_err();
            assert_eq!(err.kind(), io::ErrorKind::InvalidData);
            (err.kind(), err.to_string())
        },
    )
    .1
}

// End the pause with no intervening timeout. Both the initial connection
// and its resumed successor must drain the write before reading the reply.
fn immediate(client: &impl Client, cfg: &Arc<ServerConfig>) {
    use rustls::HandshakeKind::{Full, Resumed};
    for expected in [Full, Resumed] {
        checks::exchange(
            |tcp| {
                let mut s = tls(tcp, cfg);
                let mut b = [0];
                s.read_exact(&mut b).unwrap();
                assert_eq!(b, *b"p");
                assert_eq!(s.conn.handshake_kind(), Some(expected));
                checks::reply(&mut s, b"r");
            },
            |addr| {
                let io = Pauses {
                    tcp: dial(addr),
                    remaining: 3,
                    stops: 1,
                    finish: true,
                };
                let mut s = client.open("localhost", io).unwrap();
                assert_eq!(s.write(b"p").unwrap(), 1);
                let mut b = [0];
                s.read_exact(&mut b).unwrap();
                assert_eq!(b, *b"r");
            },
        );
    }
}
pub(super) fn check(ca: &'static [u8], config: &Arc<ServerConfig>) {
    fn run(client: &impl Client, config: &Arc<ServerConfig>) {
        for sizes in [
            &[0][..],
            &[1, 2, 3],
            &[16385],
            &[65537],
            &[7, 65529, 1],
            &[65535, 2],
        ] {
            queued(client, config, sizes);
        }
        for write in [true, false] {
            for split in [0, 3, 12, 128] {
                checks::exchange(
                    |tcp| {
                        let mut server = tls(tcp, config);
                        let mut b = [0];
                        server.read_exact(&mut b).unwrap();
                        assert_eq!(b, *b"p");
                        checks::reply(&mut server, b"r");
                    },
                    |addr| attempt(client, addr, split, write),
                );
            }
        }
    }
    run(&Reference::new(Some(ca), false), config);
    run(&Candidate::new(Some(ca), false), config);
    immediate(&Reference::new(Some(ca), true), config);
    immediate(&Candidate::new(Some(ca), true), config);
    for finish in [false, true] {
        assert_eq!(
            reject(&Reference::new(None, false), config, finish),
            reject(&Candidate::new(None, false), config, finish)
        );
    }
    eprintln!("18 partial handshake read/write comparisons passed");
}
