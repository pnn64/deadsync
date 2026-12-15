//! Scripted transport reads and empty I/O on an established connection.
use super::*;
use std::cell::Cell;
use std::io::{
    self,
    ErrorKind::{Interrupted, TimedOut, WouldBlock},
};

#[derive(Clone, Copy, Debug)]
enum Step {
    Pass,
    Error(io::ErrorKind),
    Prefix(usize, io::ErrorKind),
    OsError(i32),
    Eof,
}
struct Gate<'a> {
    tcp: TcpStream,
    step: &'a Cell<Step>,
    reads: &'a Cell<usize>,
}
impl Read for Gate<'_> {
    fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
        self.reads.set(self.reads.get() + 1);
        match self.step.get() {
            Step::Pass => self.tcp.read(out),
            Step::Error(kind) => {
                if kind == Interrupted {
                    self.step.set(Step::Error(WouldBlock));
                }
                Err(kind.into())
            }
            Step::OsError(code) => Err(io::Error::from_raw_os_error(code)),
            Step::Prefix(n, next) => {
                self.step.set(Step::Error(next));
                self.tcp.read_exact(&mut out[..n])?;
                Ok(n)
            }
            Step::Eof => Ok(0),
        }
    }
}
impl Write for Gate<'_> {
    fn write(&mut self, data: &[u8]) -> io::Result<usize> {
        self.tcp.write(data)
    }
    fn flush(&mut self) -> io::Result<()> {
        self.tcp.flush()
    }
}

fn prepare<'a, C: Client>(
    client: &'a C,
    addr: SocketAddr,
    step: &'a Cell<Step>,
    reads: &'a Cell<usize>,
) -> impl Read + Write {
    let mut s = client
        .open(
            "localhost",
            Gate {
                tcp: dial(addr),
                step,
                reads,
            },
        )
        .unwrap();
    checks::reply(&mut s, b"p");
    let mut b = [0];
    s.read_exact(&mut b).unwrap();
    assert_eq!(b, *b"r");
    s
}
fn serve(tcp: TcpStream, config: &Arc<ServerConfig>) {
    let mut s = tls(tcp, config);
    let mut b = [0];
    s.read_exact(&mut b).unwrap();
    assert_eq!(b, *b"p");
    checks::reply(&mut s, b"r");
    loop {
        s.read_exact(&mut b).unwrap();
        match b[0] {
            b'x' => checks::reply(&mut s, b"ok"),
            b'!' => break,
            _ => panic!("unexpected application data"),
        }
    }
}

fn action(s: &mut (impl Read + Write), write: bool) -> Result<usize, io::ErrorKind> {
    if write { s.write(&[]) } else { s.read(&mut []) }.map_err(|e| e.kind())
}

fn recovery(s: &mut (impl Read + Write), step: &Cell<Step>, reads: &Cell<usize>) {
    use io::ErrorKind::{ConnectionAborted, ConnectionReset, InvalidData, UnexpectedEof};
    let mut buf = [0; 2];
    for kind in [
        ConnectionReset,
        ConnectionAborted,
        InvalidData,
        UnexpectedEof,
        TimedOut,
        WouldBlock,
    ] {
        for split in [0, 1, 3, 5, 6, 12] {
            step.set(Step::Pass);
            checks::reply(s, b"x");
            reads.set(0);
            step.set(if split == 0 {
                Step::Error(kind)
            } else {
                Step::Prefix(split, kind)
            });
            let e = s.read(&mut buf).unwrap_err();
            assert_eq!(e.kind(), kind);
            assert_eq!(e.to_string(), io::Error::from(kind).to_string());
            assert_eq!(reads.get(), 1 + usize::from(split != 0));
            // An error belongs to this call only. The next one must reach
            // the transport, with any prefix still in the record buffer.
            step.set(Step::OsError(1234));
            assert_eq!(s.read(&mut buf).unwrap_err().raw_os_error(), Some(1234));
            step.set(Step::Pass);
            s.read_exact(&mut buf).unwrap();
            assert_eq!(&buf, b"ok");
        }
    }

    step.set(Step::Eof);
    reads.set(0);
    for _ in 0..2 {
        let e = s.read(&mut buf).unwrap_err();
        assert_eq!(e.kind(), UnexpectedEof);
        assert_eq!(
            e.to_string(),
            concat!(
                "peer closed connection without sending TLS close_notify: ",
                "https://docs.rs/rustls/latest/rustls/manual/_03_howto/index.html#unexpected-eof"
            )
        );
    }
    assert_eq!(reads.get(), 2);
    // The test transport can resume even after returning zero bytes.
    step.set(Step::Pass);
    checks::reply(s, b"x");
    s.read_exact(&mut buf).unwrap();
    assert_eq!(&buf, b"ok");
}

fn exercise(client: &impl Client, config: &Arc<ServerConfig>) {
    checks::exchange(
        |tcp| serve(tcp, config),
        |addr| {
            let step = Cell::new(Step::Pass);
            let reads = Cell::new(0);
            let mut s = prepare(client, addr, &step, &reads);
            for write in [false, true] {
                for kind in [
                    WouldBlock,
                    TimedOut,
                    Interrupted,
                    io::ErrorKind::UnexpectedEof,
                    io::ErrorKind::ConnectionReset,
                ] {
                    reads.set(0);
                    step.set(Step::Error(kind));
                    let expected = if write {
                        Ok(0)
                    } else if kind == Interrupted {
                        Err(WouldBlock)
                    } else {
                        Err(kind)
                    };
                    assert_eq!(action(&mut s, write), expected, "write={write} {kind:?}");
                    assert_eq!(reads.get(), 1 + usize::from(kind == Interrupted));
                }
                for split in [1, 3, 5, 6, 12] {
                    step.set(Step::Pass);
                    checks::reply(&mut s, b"x");
                    reads.set(0);
                    step.set(Step::Prefix(split, WouldBlock));
                    let expected = if write { Ok(0) } else { Err(WouldBlock) };
                    assert_eq!(
                        action(&mut s, write),
                        expected,
                        "write={write} split={split}"
                    );
                    assert_eq!(reads.get(), if write { 1 } else { 2 });
                    step.set(Step::Pass);
                    assert_eq!(action(&mut s, false), Ok(0));
                    step.set(Step::Error(TimedOut));
                    reads.set(0);
                    assert_eq!(action(&mut s, false), Ok(0));
                    assert_eq!(action(&mut s, true), Ok(0));
                    let mut b = [0; 2];
                    s.read_exact(&mut b).unwrap();
                    assert_eq!(b, *b"ok");
                    assert_eq!(reads.get(), 0);
                }
            }
            recovery(&mut s, &step, &reads);
            checks::reply(&mut s, b"!");
            step.set(Step::Eof);
            assert_eq!(action(&mut s, false), Ok(0));
            assert_eq!(
                s.read(&mut [0]).unwrap_err().kind(),
                io::ErrorKind::UnexpectedEof
            );
            step.set(Step::Pass);
            drop(s);
        },
    );
}

pub(super) fn check(ca: &'static [u8], cfg: &Arc<ServerConfig>) {
    exercise(&Reference::new(Some(ca), false), cfg);
    eprintln!("reference empty I/O and read recovery passed");
    exercise(&Candidate::new(Some(ca), false), cfg);
    eprintln!("21 zero-length I/O comparisons passed");
    eprintln!("37 read recovery comparisons passed");
}

#[cfg(any(windows, all(target_os = "linux", target_arch = "x86_64")))]
pub(super) fn measure(name: &str, ca: &'static [u8], cfg: &Arc<ServerConfig>) {
    std::thread::scope(|scope| {
        let start = || {
            let (listener, addr) = listen();
            scope.spawn(move || serve(socket(listener.accept().unwrap().0), cfg));
            addr
        };
        let old = Reference::new(Some(ca), false);
        let new = Candidate::new(Some(ca), false);
        let step = Cell::new(Step::Pass);
        let reads = Cell::new(0);
        let mut a = prepare(&old, start(), &step, &reads);
        let mut b = prepare(&new, start(), &step, &reads);
        for buffered in [false, true] {
            if buffered {
                step.set(Step::Pass);
                checks::reply(&mut a, b"x");
                checks::reply(&mut b, b"x");
                assert_eq!(action(&mut a, false), Ok(0));
                assert_eq!(action(&mut b, false), Ok(0));
            }
            step.set(Step::Error(WouldBlock));
            for (op, write) in [("read", false), ("write", true)] {
                reads.set(0);
                let expected = if write || buffered {
                    Ok(0)
                } else {
                    Err(WouldBlock)
                };
                let prefix = if buffered { "buffered_" } else { "" };
                bench::counter::compare(
                    &format!("{name}_empty_{prefix}{op}"),
                    4096,
                    || assert_eq!(std::hint::black_box(action(&mut a, write)), expected),
                    || assert_eq!(std::hint::black_box(action(&mut b, write)), expected),
                );
                assert_eq!(reads.get() == 0, buffered);
            }
        }
        let mut reply = [0; 2];
        a.read_exact(&mut reply).unwrap();
        assert_eq!(&reply, b"ok");
        b.read_exact(&mut reply).unwrap();
        assert_eq!(&reply, b"ok");
        fn retry(s: &mut (impl Read + Write), step: &Cell<Step>) {
            step.set(Step::Pass);
            checks::reply(s, b"x");
            step.set(Step::Prefix(6, io::ErrorKind::ConnectionReset));
            let mut buf = [0; 2];
            assert_eq!(
                s.read(&mut buf).unwrap_err().kind(),
                io::ErrorKind::ConnectionReset
            );
            step.set(Step::Pass);
            s.read_exact(&mut buf).unwrap();
            assert_eq!(&buf, b"ok");
        }
        bench::counter::compare(
            &format!("{name}_read_retry"),
            32,
            || retry(&mut a, &step),
            || retry(&mut b, &step),
        );
        for (case, input, kind) in [
            (
                "reset",
                Step::Error(io::ErrorKind::ConnectionReset),
                io::ErrorKind::ConnectionReset,
            ),
            ("eof", Step::Eof, io::ErrorKind::UnexpectedEof),
        ] {
            step.set(input);
            reads.set(0);
            bench::counter::compare(
                &format!("{name}_read_{case}"),
                4096,
                || {
                    assert_eq!(
                        std::hint::black_box(a.read(&mut [0]).unwrap_err()).kind(),
                        kind
                    )
                },
                || {
                    assert_eq!(
                        std::hint::black_box(b.read(&mut [0]).unwrap_err()).kind(),
                        kind
                    )
                },
            );
            assert_ne!(reads.get(), 0);
        }
        checks::reply(&mut a, b"!");
        checks::reply(&mut b, b"!");
    });
}
