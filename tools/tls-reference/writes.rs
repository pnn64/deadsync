//! Compare bytes accepted per call and ciphertext length, including
//! transport backpressure in the middle of a multi-record write.
use super::*;
use std::cell::Cell;
use std::io::{self, ErrorKind};

#[derive(Clone, Copy, Debug)]
enum Fault {
    Write(ErrorKind),
    Zero,
    Flush,
}

struct Gate<'a> {
    tcp: TcpStream,
    writing: &'a Cell<bool>,
    allowance: &'a Cell<usize>,
    sent: &'a Cell<usize>,
    fault: &'a Cell<Fault>,
}

impl Read for Gate<'_> {
    fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
        // A blocked write can cause the reference to poll for input.
        // Our peer needs the remaining plaintext before it can reply.
        if self.writing.get() {
            return Err(io::ErrorKind::WouldBlock.into());
        }
        self.tcp.read(out)
    }
}
impl Write for Gate<'_> {
    fn write(&mut self, data: &[u8]) -> io::Result<usize> {
        let n = self.allowance.get().min(data.len());
        if n == 0 {
            return match self.fault.get() {
                Fault::Write(kind) => Err(kind.into()),
                Fault::Zero => Ok(0),
                Fault::Flush => unreachable!(),
            };
        }
        let sent = self.tcp.write(&data[..n])?;
        self.allowance.set(self.allowance.get() - sent);
        self.sent.set(self.sent.get() + sent);
        Ok(sent)
    }
    fn flush(&mut self) -> io::Result<()> {
        if self.writing.get() && matches!(self.fault.get(), Fault::Flush) {
            return Err(ErrorKind::BrokenPipe.into());
        }
        self.tcp.flush()
    }
}

#[derive(Debug, PartialEq)]
struct Observation {
    accepted: usize,
    sent: usize,
    flush: Result<(), io::ErrorKind>,
    total: usize,
}

fn exercise(client: &impl Client, cfg: &Arc<ServerConfig>, update: bool) -> Vec<Observation> {
    let data: Vec<_> = (0..131073).map(|i| (i % 251) as u8).collect();
    let mut cases: Vec<_> = [
        0, 1, 1023, 1024, 1025, 16383, 16384, 16385, 32767, 32768, 32769, 49153, 65508, 65509,
        65510, 65535, 65536, 65537, 131073,
    ]
    .map(|n| (n, usize::MAX))
    .into();
    cases.extend([0, 1, 26, 27, 28, 16384, 16406, 16413, 32791, 49152, 65535].map(|n| (65537, n)));
    checks::exchange(
        |tcp| {
            let mut s = tls(tcp, cfg);
            let mut buf = vec![0; data.len()];
            s.read_exact(&mut buf[..1]).unwrap();
            for &(n, _) in &cases {
                if update {
                    s.conn.refresh_traffic_keys().unwrap();
                }
                checks::reply(&mut s, b"r");
                s.read_exact(&mut buf[..n]).unwrap();
                assert_eq!(&buf[..n], &data[..n]);
                s.read_exact(&mut buf[..1]).unwrap();
                assert_eq!(buf[0], 0xff);
            }
            checks::reply(&mut s, b"!");
        },
        |addr| {
            let writing = Cell::new(false);
            let fault = Cell::new(Fault::Write(ErrorKind::WouldBlock));
            let allowance = Cell::new(usize::MAX);
            let sent = Cell::new(0);
            let mut s = client
                .open(
                    "localhost",
                    Gate {
                        tcp: dial(addr),
                        writing: &writing,
                        allowance: &allowance,
                        fault: &fault,
                        sent: &sent,
                    },
                )
                .unwrap();
            checks::reply(&mut s, b"p");
            let mut observed = vec![];
            let mut ready = [0];
            for &(n, limit) in &cases {
                s.read_exact(&mut ready).unwrap();
                assert_eq!(&ready, b"r");
                writing.set(true);
                allowance.set(limit);
                sent.set(0);
                let accepted = s.write(&data[..n]).unwrap();
                let before = sent.get();
                let flush = s.flush().map_err(|e| e.kind());
                allowance.set(usize::MAX);
                s.flush().unwrap();
                observed.push(Observation {
                    accepted,
                    sent: before,
                    flush,
                    total: sent.get(),
                });
                s.write_all(&data[accepted..n]).unwrap();
                checks::reply(&mut s, &[0xff]);
                writing.set(false);
            }
            s.read_exact(&mut ready).unwrap();
            assert_eq!(&ready, b"!");
            observed
        },
    )
    .1
}

// A persistent socket error can occur before the first byte, inside a
// record or after an earlier record has already gone out. Recover the
// transport and require the server to decrypt each message exactly once.
fn errors(client: &impl Client, cfg: &Arc<ServerConfig>, update: bool) -> usize {
    let mut cases = Vec::new();
    for kind in [
        ErrorKind::BrokenPipe,
        ErrorKind::ConnectionReset,
        ErrorKind::TimedOut,
        ErrorKind::Interrupted,
    ] {
        for limit in [0, 3, 27, 16406, 16413, 32767] {
            cases.push((Fault::Write(kind), limit));
        }
    }
    cases.extend([
        (Fault::Zero, 0),
        (Fault::Zero, 27),
        (Fault::Flush, usize::MAX),
    ]);
    let data: Vec<_> = (0..32769).map(|i| (i % 251) as u8).collect();
    checks::exchange(
        |tcp| {
            let mut s = tls(tcp, cfg);
            let mut received = vec![0; data.len()];
            s.read_exact(&mut received[..1]).unwrap();
            for _ in &cases {
                if update {
                    s.conn.refresh_traffic_keys().unwrap();
                }
                checks::reply(&mut s, b"r+");
                s.read_exact(&mut received).unwrap();
                assert_eq!(received, data);
                s.read_exact(&mut received[..1]).unwrap();
                assert_eq!(received[0], 0xff);
            }
            checks::reply(&mut s, b"!");
        },
        |addr| {
            let writing = Cell::new(false);
            let allowance = Cell::new(usize::MAX);
            let sent = Cell::new(0);
            let fault = Cell::new(Fault::Write(ErrorKind::WouldBlock));
            let mut s = client
                .open(
                    "localhost",
                    Gate {
                        tcp: dial(addr),
                        writing: &writing,
                        allowance: &allowance,
                        sent: &sent,
                        fault: &fault,
                    },
                )
                .unwrap();
            checks::reply(&mut s, b"p");
            let mut byte = [0];
            for &(issue, limit) in &cases {
                s.read_exact(&mut byte).unwrap();
                assert_eq!(&byte, b"r");
                fault.set(issue);
                writing.set(true);
                sent.set(0);
                allowance.set(limit);
                assert_eq!(
                    s.write(&data).map_err(|e| e.kind()),
                    Ok(data.len()),
                    "accepted {issue:?} after {limit}"
                );
                if limit != usize::MAX {
                    assert_eq!(sent.get(), limit);
                }
                // Already buffered plaintext must remain immediately readable.
                assert_eq!(s.read(&mut byte).unwrap(), 1);
                assert_eq!(&byte, b"+");
                let expected = match issue {
                    Fault::Write(kind) => kind,
                    Fault::Zero => ErrorKind::WriteZero,
                    Fault::Flush => ErrorKind::BrokenPipe,
                };
                assert_eq!(
                    s.flush().unwrap_err().kind(),
                    expected,
                    "flush {issue:?} after {limit}"
                );
                if let Fault::Write(kind) = issue {
                    assert_eq!(s.write(b"unused").unwrap_err().kind(), kind);
                    assert_eq!(s.read(&mut byte).unwrap_err().kind(), kind);
                    assert_eq!(s.flush().unwrap_err().kind(), kind);
                }
                writing.set(false);
                allowance.set(usize::MAX);
                s.flush().unwrap();
                checks::reply(&mut s, &[0xff]);
            }
            s.read_exact(&mut byte).unwrap();
            assert_eq!(&byte, b"!");
        },
    );
    cases.len()
}

pub(super) fn check(ca: &'static [u8], cfg: &Arc<ServerConfig>, tls13: bool) {
    let old = Reference::new(Some(ca), false);
    let new = Candidate::new(Some(ca), false);
    for update in [false, true] {
        if update && !tls13 {
            continue;
        }
        let count = errors(&old, cfg, update);
        assert_eq!(errors(&new, cfg, update), count);
        eprintln!("{count} write failure comparisons passed, tls13={tls13} update={update}");
        let a = exercise(&old, cfg, update);
        let b = exercise(&new, cfg, update);
        for (i, (x, y)) in a.iter().zip(&b).enumerate() {
            assert_eq!(x, y, "tls13={tls13} update={update} case={i}");
        }
        eprintln!(
            "{} write comparisons passed, tls13={tls13} update={update}",
            a.len()
        );
    }
}

// Time an accepted application write, a failed flush and a successful
// retry. The peer must consume and acknowledge the exact plaintext.
#[cfg(any(windows, all(target_os = "linux", target_arch = "x86_64")))]
pub(super) fn measure(name: &str, ca: &'static [u8], cfg: &Arc<ServerConfig>) {
    for (size, limit) in [(64, 0), (32769, 16413)] {
        let data = vec![0x5a; size];
        let writing = Cell::new(false);
        let allowance = Cell::new(usize::MAX);
        let sent = Cell::new(0);
        let fault = Cell::new(Fault::Write(ErrorKind::BrokenPipe));
        std::thread::scope(|scope| {
            let start = || {
                let (listener, addr) = listen();
                let expected = &data;
                scope.spawn(move || {
                    let mut s = tls(socket(listener.accept().unwrap().0), cfg);
                    let mut buf = vec![0; size];
                    loop {
                        s.read_exact(&mut buf[..1]).unwrap();
                        if buf[0] == 0 {
                            break;
                        }
                        s.read_exact(&mut buf[1..]).unwrap();
                        assert_eq!(&buf, expected);
                        checks::reply(&mut s, b"!");
                    }
                });
                Gate {
                    tcp: dial(addr),
                    writing: &writing,
                    allowance: &allowance,
                    sent: &sent,
                    fault: &fault,
                }
            };
            let old = Reference::new(Some(ca), false);
            let new = Candidate::new(Some(ca), false);
            let mut a = old.open("localhost", start()).unwrap();
            let mut b = new.open("localhost", start()).unwrap();
            a.flush().unwrap();
            b.flush().unwrap();
            fn round_trip(
                s: &mut (impl Read + Write),
                data: &[u8],
                limit: usize,
                sent: &Cell<usize>,
                allowance: &Cell<usize>,
                writing: &Cell<bool>,
            ) {
                sent.set(0);
                allowance.set(limit);
                writing.set(true);
                assert_eq!(s.write(data).unwrap(), data.len());
                assert_eq!(sent.get(), limit);
                assert_eq!(s.flush().unwrap_err().kind(), ErrorKind::BrokenPipe);
                allowance.set(usize::MAX);
                writing.set(false);
                s.flush().unwrap();
                let mut ack = [0];
                s.read_exact(&mut ack).unwrap();
                assert_eq!(&ack, b"!");
            }
            bench::counter::compare(
                &format!("{name}_retry_write_{size}"),
                32,
                || round_trip(&mut a, &data, limit, &sent, &allowance, &writing),
                || round_trip(&mut b, &data, limit, &sent, &allowance, &writing),
            );
            checks::reply(&mut a, &[0]);
            checks::reply(&mut b, &[0]);
        });
    }
}
