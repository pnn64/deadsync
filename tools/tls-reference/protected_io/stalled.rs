//! Keep the final client flight stalled across application calls, then
//! verify the peer receives all accepted application bytes in order.
use super::*;
use std::cell::Cell;

#[derive(Default, Debug, PartialEq, Eq, Clone, Copy)]
struct Calls {
    writes: usize,
    flushes: usize,
    reads: usize,
}
#[derive(Default)]
struct Control {
    calls: Cell<Calls>,
    open: Cell<bool>,
    error: Cell<Option<io::ErrorKind>>,
}
struct Gate<'a> {
    tcp: TcpStream,
    control: &'a Control,
    received: bool,
    stopped: bool,
    left: usize,
}
impl Read for Gate<'_> {
    fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
        if self.stopped && !self.control.open.get() {
            let mut calls = self.control.calls.get();
            calls.reads += 1;
            self.control.calls.set(calls);
            return Err(WouldBlock.into());
        }
        let n = self.tcp.read(out)?;
        self.received |= n != 0;
        Ok(n)
    }
}
impl Write for Gate<'_> {
    fn write(&mut self, data: &[u8]) -> io::Result<usize> {
        if !self.received || self.control.open.get() {
            return self.tcp.write(data);
        }
        if self.left != 0 {
            let n = self.tcp.write(&data[..self.left.min(data.len())])?;
            self.left -= n;
            return Ok(n);
        }
        self.stopped = true;
        let mut calls = self.control.calls.get();
        calls.writes += 1;
        self.control.calls.set(calls);
        match self.control.error.take() {
            Some(e) => Err(e.into()),
            None => Ok(0),
        }
    }
    fn flush(&mut self) -> io::Result<()> {
        if self.stopped && !self.control.open.get() {
            let mut calls = self.control.calls.get();
            calls.flushes += 1;
            self.control.calls.set(calls);
        }
        self.tcp.flush()
    }
}
#[derive(Debug, Clone, Copy)]
enum Op {
    Flush,
    Read,
    EmptyRead,
    Write,
    EmptyWrite,
}
use Op::{EmptyRead, EmptyWrite, Flush};
const OPS: [Op; 5] = [Flush, Op::Read, EmptyRead, Op::Write, EmptyWrite];
type Observation = (Result<usize, io::ErrorKind>, Calls);

fn run(
    client: &impl Client,
    cfg: &Arc<ServerConfig>,
    resumed: bool,
    left: usize,
    first: Op,
    error: Option<io::ErrorKind>,
) -> Vec<Observation> {
    let (kind, obs) = checks::exchange(
        |tcp| {
            let mut s = tls(tcp, cfg);
            let mut got = Vec::new();
            loop {
                let mut b = [0];
                s.read_exact(&mut b).unwrap();
                if b[0] == 255 {
                    break;
                }
                got.push(b[0]);
            }
            checks::reply(&mut s, &[got.len() as u8]);
            checks::reply(&mut s, &got);
            s.conn.handshake_kind().unwrap()
        },
        |addr| {
            let control = Control::default();
            control.error.set(error);
            let mut s = client
                .open(
                    "localhost",
                    Gate {
                        tcp: dial(addr),
                        control: &control,
                        received: false,
                        stopped: false,
                        left,
                    },
                )
                .unwrap();
            let mut expected = Vec::new();
            let mut obs = Vec::new();
            for (i, op) in [
                first,
                Flush,
                Flush,
                Op::Read,
                EmptyRead,
                Op::Write,
                EmptyWrite,
                Op::Write,
                Flush,
            ]
            .into_iter()
            .enumerate()
            {
                let result = match op {
                    Flush => s.flush().map(|_| 0),
                    Op::Read => s.read(&mut [0]),
                    EmptyRead => s.read(&mut []),
                    Op::Write => s.write(&[i as u8]),
                    EmptyWrite => s.write(&[]),
                }
                .map_err(|e| e.kind());
                if matches!(op, Op::Write) && result == Ok(1) {
                    expected.push(i as u8);
                }
                obs.push((result, control.calls.take()));
            }
            control.open.set(true);
            checks::reply(&mut s, &[255]);
            let mut n = [0];
            s.read_exact(&mut n).unwrap();
            assert_eq!(n[0] as usize, expected.len());
            let mut got = vec![0; expected.len()];
            s.read_exact(&mut got).unwrap();
            assert_eq!(got, expected);
            obs
        },
    );
    assert_eq!(
        kind,
        if resumed {
            rustls::HandshakeKind::Resumed
        } else {
            rustls::HandshakeKind::Full
        }
    );
    obs
}

pub(super) fn check(ca: &'static [u8], cfg: &Arc<ServerConfig>, resumed: bool) {
    let old = Reference::new(Some(ca), resumed);
    let new = Candidate::new(Some(ca), resumed);
    if resumed {
        checks::exchange(
            |tcp| peer(tcp, cfg),
            |addr| attempt(&old, addr, true).unwrap(),
        );
        checks::exchange(
            |tcp| peer(tcp, cfg),
            |addr| attempt(&new, addr, true).unwrap(),
        );
    }
    let mut count = 0;
    for left in [0, 3, 6, 12, 48] {
        for first in OPS {
            for error in [None, Some(io::ErrorKind::BrokenPipe), Some(WouldBlock)] {
                let a = run(&old, cfg, resumed, left, first, error);
                let b = run(&new, cfg, resumed, left, first, error);
                assert_eq!(a.len(), b.len());
                for (i, (x, y)) in a.iter().zip(&b).enumerate() {
                    assert_eq!(
                        x, y,
                        "resumed={resumed} prefix={left} {first:?} {error:?} step {i}"
                    );
                }
                count += a.len();
            }
        }
    }
    eprintln!("{count} persistent stall comparisons passed, resumed={resumed}");
}

#[cfg(any(windows, all(target_os = "linux", target_arch = "x86_64")))]
pub(in super::super) fn attempt_stalled(client: &impl Client, addr: SocketAddr) {
    let control = Control::default();
    let mut s = client
        .open(
            "localhost",
            Gate {
                tcp: dial(addr),
                control: &control,
                received: false,
                stopped: false,
                left: 12,
            },
        )
        .unwrap();
    for _ in 0..4 {
        assert_eq!(s.flush().unwrap_err().kind(), io::ErrorKind::WriteZero);
    }
    assert_eq!(s.write(b"p").unwrap(), 1);
    control.open.set(true);
    s.flush().unwrap();
    let mut byte = [0];
    s.read_exact(&mut byte).unwrap();
    assert_eq!(byte, *b"r");
}
