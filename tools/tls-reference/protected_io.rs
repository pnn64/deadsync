//! Stop inside the header and body of server handshake records after ServerHello.
//! Fragmentation is controlled by the local peer. No sleeps or TCP packet
//! boundary assumptions are needed to reproduce the interruption.
use super::*;
use std::io::{
    self,
    ErrorKind::{Interrupted, TimedOut, WouldBlock},
};

struct Poll<const RECOVERY: bool> {
    tcp: TcpStream,
    header: [u8; 5],
    offset: usize,
    end: usize,
    pause: u8,
    tls12: bool,
    interrupt: bool,
    done: bool,
}

impl<const RECOVERY: bool> Write for Poll<RECOVERY> {
    fn write(&mut self, data: &[u8]) -> io::Result<usize> {
        // After the client response, deliver application data and tickets normally.
        self.done |= !self.tls12 && self.interrupt;
        self.tcp.write(data)
    }
    fn flush(&mut self) -> io::Result<()> {
        self.tcp.flush()
    }
}
impl<const RECOVERY: bool> Read for Poll<RECOVERY> {
    fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
        if self.done || out.is_empty() {
            return self.tcp.read(out);
        }
        if self.pause != 0 {
            self.pause -= 1;
            return match self.pause {
                4 => Err(io::ErrorKind::ConnectionReset.into()),
                3 => Err(io::ErrorKind::InvalidData.into()),
                2 => Ok(0),
                1 => Err(TimedOut.into()),
                _ => Err(WouldBlock.into()),
            };
        }
        if self.offset == self.end {
            let first = self.end == 0;
            self.tcp.read_exact(&mut self.header)?;
            self.offset = 0;
            self.end = 5 + usize::from(u16::from_be_bytes([self.header[3], self.header[4]]));
            self.interrupt = if self.tls12 {
                !first && matches!(self.header[0], 20 | 22)
            } else {
                self.header[0] == 23
            };
        }
        let middle = 5 + (self.end - 5) / 2;
        let stop = if self.interrupt && self.offset < 3 {
            3
        } else if self.interrupt && self.offset < middle {
            middle
        } else {
            self.end
        };
        let n = out.len().min(stop - self.offset);
        let got = if self.offset < 5 {
            let n = n.min(5 - self.offset);
            out[..n].copy_from_slice(&self.header[self.offset..self.offset + n]);
            n
        } else {
            self.tcp.read(&mut out[..n])?
        };
        self.offset += got;
        if self.interrupt && self.offset == stop && stop < self.end {
            self.pause = if RECOVERY { 5 } else { 2 };
        }
        Ok(got)
    }
}

pub(super) fn attempt(client: &impl Client, addr: SocketAddr, tls12: bool) -> io::Result<()> {
    interrupted::<false>(client, addr, tls12)
}

fn interrupted<const RECOVERY: bool>(
    client: &impl Client,
    addr: SocketAddr,
    tls12: bool,
) -> io::Result<()> {
    let tcp = Poll::<RECOVERY> {
        tcp: dial(addr),
        header: [0; 5],
        offset: 0,
        end: 0,
        pause: 0,
        tls12,
        interrupt: false,
        done: false,
    };
    let mut s = client.open("localhost", tcp)?;
    let mut pauses = 0;
    loop {
        match s.flush() {
            Err(e) if RECOVERY && e.kind() == io::ErrorKind::ConnectionReset => {
                // Transport InvalidData must not be mistaken for a TLS rejection.
                for kind in [
                    io::ErrorKind::InvalidData,
                    io::ErrorKind::UnexpectedEof,
                    TimedOut,
                    WouldBlock,
                ] {
                    assert_eq!(s.flush().unwrap_err().kind(), kind);
                }
                pauses += 1;
            }
            Err(e) if !RECOVERY && e.kind() == TimedOut => {
                assert_eq!(s.flush().unwrap_err().kind(), WouldBlock);
                pauses += 1;
            }
            Err(e) => return Err(e),
            Ok(()) => break,
        }
    }
    assert!(pauses >= 2 && pauses % 2 == 0);
    checks::reply(&mut s, b"p");
    let mut byte = [0];
    s.read_exact(&mut byte)?;
    assert_eq!(byte, *b"r");
    Ok(())
}

fn peer(tcp: TcpStream, config: &Arc<ServerConfig>) -> rustls::HandshakeKind {
    let mut s = tls(tcp, config);
    let mut b = [0];
    s.read_exact(&mut b).unwrap();
    assert_eq!(b, *b"p");
    checks::reply(&mut s, b"r");
    s.conn.handshake_kind().unwrap()
}

fn run(client: &impl Client, config: &Arc<ServerConfig>, resumed: bool, tls12: bool) {
    for expected in [rustls::HandshakeKind::Full, rustls::HandshakeKind::Resumed] {
        let (kind, ()) = checks::exchange(
            |tcp| peer(tcp, config),
            |addr| interrupted::<true>(client, addr, tls12).unwrap(),
        );
        assert_eq!(kind, expected);
        if !resumed {
            break;
        }
    }
}

fn rejected(
    client: &impl Client,
    config: &Arc<ServerConfig>,
    tls12: bool,
) -> (io::ErrorKind, String) {
    checks::exchange(
        |tcp| {
            flight::with_body(20, if tls12 { &[0; 12] } else { &[0; 32] }, || {
                let mut s = tls(tcp, config);
                assert!(s.read(&mut [0]).is_err());
            });
        },
        |addr| {
            let err = attempt(client, addr, tls12).unwrap_err();
            assert_eq!(err.kind(), io::ErrorKind::InvalidData);
            (err.kind(), err.to_string())
        },
    )
    .1
}

pub(super) mod stalled;

pub(super) fn stalls(tls12: bool, ca: &'static [u8], default: &Arc<ServerConfig>) {
    if tls12 {
        let keys = rustls::crypto::aws_lc_rs::Ticketer::new().unwrap();
        let tickets = renewal::peer(default, &keys, 60, false);
        stalled::check(ca, &tickets, false);
        stalled::check(ca, &tickets, true);
    } else {
        stalled::check(ca, default, false);
    }
}

pub(super) fn check(tls12: bool, ca: &'static [u8], default: &Arc<ServerConfig>) {
    stalls(tls12, ca, default);
    use flight::Cipher::*;
    for cipher in [Aes128, Aes256, ChaCha] {
        for size in [None, Some(128)] {
            let mut config = flight::protected_peer(tls12, cipher);
            let cfg = Arc::make_mut(&mut config);
            cfg.max_fragment_size = size;
            cfg.send_tls13_tickets = 1;
            run(&Reference::new(Some(ca), true), &config, true, tls12);
            run(&Candidate::new(Some(ca), true), &config, true, tls12);
        }
    }
    let mut config = auth::peer(ca, tls12, &[0x0403, 0x0804], 16, false);
    Arc::make_mut(&mut config).max_fragment_size = Some(96);
    run(&Reference::new(Some(ca), false), &config, false, tls12);
    run(&Candidate::new(Some(ca), false), &config, false, tls12);
    let config = flight::protected_peer(tls12, ChaCha);
    assert_eq!(
        rejected(&Reference::new(Some(ca), false), &config, tls12),
        rejected(&Candidate::new(Some(ca), false), &config, tls12)
    );
    if tls12 {
        let keys = rustls::crypto::aws_lc_rs::Ticketer::new().unwrap();
        let tickets = renewal::peer(default, &keys, 60, false);
        run(&Reference::new(Some(ca), true), &tickets, true, true);
        run(&Candidate::new(Some(ca), true), &tickets, true, true);
        for resumed in [false, true] {
            writes(&Reference::new(Some(ca), resumed), &tickets, resumed, true);
            writes(&Candidate::new(Some(ca), resumed), &tickets, resumed, true);
        }
        eprintln!("TLS 1.2 interrupted handshake: 16 read and 96 write comparisons passed");
    } else {
        writes(&Reference::new(Some(ca), false), default, false, false);
        writes(&Candidate::new(Some(ca), false), default, false, false);
        eprintln!("TLS 1.3 protected handshake: 14 read and 48 write comparisons passed");
    }
}

fn writes(client: &impl Client, config: &Arc<ServerConfig>, resumed: bool, tls12: bool) {
    use rustls::HandshakeKind::{Full, Resumed};
    if resumed {
        let (kind, ()) = checks::exchange(
            |tcp| peer(tcp, config),
            |addr| attempt(client, addr, tls12).unwrap(),
        );
        assert_eq!(kind, Full);
    }
    use checks::Stop::{Flush, Write};
    let mut cases = vec![Flush(WouldBlock), Flush(Interrupted), Flush(TimedOut)];
    for n in [0, 3, 6, 12, 48] {
        cases.extend([
            Write(n, TimedOut, 2),
            Write(n, WouldBlock, 1),
            Write(n, Interrupted, 1),
            checks::Stop::Zero(n, 1),
            checks::Stop::Zero(n, 2),
            checks::Stop::Zero(n, 3),
            Write(n, io::ErrorKind::WriteZero, 1),
            Write(n, io::ErrorKind::BrokenPipe, 2),
        ]);
        if !tls12 || resumed {
            cases.push(checks::Stop::BlockedWrite(n));
        } else {
            // The full TLS 1.2 handshake still needs the client flight
            // before the peer can reply. Report a second block directly.
            cases.push(Write(n, WouldBlock, 2));
        }
    }
    for stop in cases {
        // With no HelloRetryRequest, the first client write after a server
        // read starts the TLS 1.2 client flight or the TLS 1.3 Finished.
        let (kind, ()) = checks::exchange(
            |tcp| peer(tcp, config),
            |addr| checks::stalled_client(client, addr, true, stop),
        );
        assert_eq!(kind, if resumed { Resumed } else { Full });
    }
}
