//! Application data arriving while the client has unsent ciphertext.
use super::*;
use std::cell::{Cell, RefCell};
use std::io::{
    self,
    ErrorKind::{TimedOut, WouldBlock},
};

#[derive(Debug, Clone, Copy)]
enum Input {
    Pass,
    Block,
    Timeout,
    Record,
    Prefix(usize),
}
#[derive(Clone, Copy, Debug)]
enum Op {
    Read,
    Write,
    Flush,
    EmptyRead,
    EmptyWrite,
}
#[derive(Clone, Copy, Debug)]
enum Stop {
    Block,
    Zero,
    ZeroOnce,
    WriteError,
    FlushError,
}
struct Control {
    input: Cell<Input>,
    stop: Cell<Stop>,
    windows: RefCell<Option<Vec<(usize, usize)>>>,
    allowance: Cell<usize>,
    reads: Cell<usize>,
    writes: Cell<usize>,
    flushes: Cell<usize>,
}
impl Control {
    fn new() -> Self {
        Self {
            input: Cell::new(Input::Pass),
            stop: Cell::new(Stop::Block),
            windows: RefCell::new(None),
            allowance: Cell::new(usize::MAX),
            reads: Cell::new(0),
            writes: Cell::new(0),
            flushes: Cell::new(0),
        }
    }
}
struct Gate<'a>(TcpStream, &'a Control);
impl Read for Gate<'_> {
    fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
        let c = self.1;
        c.reads.set(c.reads.get() + 1);
        match c.input.get() {
            Input::Pass => self.0.read(out),
            Input::Block => Err(WouldBlock.into()),
            Input::Timeout => Err(TimedOut.into()),
            Input::Prefix(n) => {
                self.0.read_exact(&mut out[..n])?;
                c.input.set(Input::Block);
                Ok(n)
            }
            Input::Record => {
                self.0.read_exact(&mut out[..5])?;
                let end = 5 + usize::from(u16::from_be_bytes([out[3], out[4]]));
                self.0.read_exact(&mut out[5..end])?;
                c.input.set(Input::Block);
                Ok(end)
            }
        }
    }
}
impl Write for Gate<'_> {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        let c = self.1;
        c.writes.set(c.writes.get() + 1);
        let n = buf.len().min(c.allowance.get());
        if n == 0 {
            return match c.stop.get() {
                Stop::Block => Err(WouldBlock.into()),
                Stop::WriteError => Err(io::ErrorKind::WriteZero.into()),
                Stop::Zero | Stop::FlushError => Ok(0),
                Stop::ZeroOnce => {
                    c.allowance.set(usize::MAX);
                    Ok(0)
                }
            };
        }
        let sent = self.0.write(&buf[..n])?;
        c.allowance.set(c.allowance.get() - sent);
        Ok(sent)
    }
    fn write_vectored(&mut self, data: &[io::IoSlice<'_>]) -> io::Result<usize> {
        let Some(first) = data.first() else {
            return Ok(0);
        };
        if let Some(log) = self.1.windows.borrow_mut().as_mut() {
            log.push((data.len(), first.len()));
        }
        self.write(first)
    }
    fn flush(&mut self) -> io::Result<()> {
        self.1.flushes.set(self.1.flushes.get() + 1);
        if self.1.allowance.get() == 0 && matches!(self.1.stop.get(), Stop::FlushError) {
            return Err(io::ErrorKind::BrokenPipe.into());
        }
        self.0.flush()
    }
}

fn serve(tcp: TcpStream, cfg: &Arc<ServerConfig>) {
    let mut s = tls(tcp, cfg);
    let mut buf = [0; 2];
    loop {
        s.read_exact(&mut buf[..1]).unwrap();
        match buf[0] {
            b'p' => checks::reply(&mut s, b"r"),
            b'?' => {
                checks::reply(&mut s, b"ok");
                s.read_exact(&mut buf).unwrap();
                assert_eq!(&buf, b"ab");
                checks::reply(&mut s, b"!");
            }
            b'x' => {
                let mut data = [0; 130];
                s.read_exact(&mut data).unwrap();
                assert_eq!(data, std::array::from_fn(|i| i as u8));
                checks::reply(&mut s, b"!");
            }
            b'.' => break,
            _ => panic!("unexpected request"),
        }
    }
}
fn open<'a, C: Client>(client: &'a C, addr: SocketAddr, c: &'a Control) -> impl Read + Write {
    let mut s = client.open("localhost", Gate(dial(addr), c)).unwrap();
    checks::reply(&mut s, b"p");
    let mut r = [0];
    s.read_exact(&mut r).unwrap();
    assert_eq!(&r, b"r");
    s
}
#[derive(Clone, Copy, Debug, PartialEq)]
struct Observation {
    first_reads: usize,
    result: Result<usize, io::ErrorKind>,
    reads: usize,
    writes: usize,
    flushes: usize,
}
#[derive(Clone, Copy, Debug)]
struct Case {
    op: Op,
    input: Input,
    first: bool,
    initial: usize,
    extra: usize,
    stop: Stop,
}

fn trial(s: &mut (impl Read + Write), c: &Control, case: Case) -> Observation {
    checks::reply(s, b"?");
    c.reads.set(0);
    c.writes.set(0);
    c.flushes.set(0);
    c.input
        .set(if case.first { case.input } else { Input::Block });
    c.allowance.set(case.initial);
    // Keep the first record queued. ZeroOnce recovers on the next operation.
    c.stop.set(match case.stop {
        Stop::ZeroOnce => Stop::Zero,
        stop => stop,
    });
    assert_eq!(s.write(b"a").unwrap(), 1);
    let first_reads = c.reads.get();
    c.allowance.set(case.extra);
    c.stop.set(case.stop);
    if !case.first {
        c.input.set(case.input);
    }
    let mut reply = [0; 2];
    let result = match case.op {
        Op::Read => s.read(&mut reply),
        Op::EmptyRead => s.read(&mut []),
        Op::EmptyWrite => s.write(&[]),
        Op::Write => s.write(b"b"),
        Op::Flush => s.flush().map(|_| 0),
    }
    .map_err(|e| e.kind());
    let observed = Observation {
        first_reads,
        result,
        reads: c.reads.get(),
        writes: c.writes.get(),
        flushes: c.flushes.get(),
    };
    c.allowance.set(usize::MAX);
    c.input.set(Input::Pass);
    if !matches!(case.op, Op::Write) || result != Ok(1) {
        s.write_all(b"b").unwrap();
    }
    s.flush().unwrap();
    let got = if matches!(case.op, Op::Read) {
        result.unwrap_or(0)
    } else {
        0
    };
    s.read_exact(&mut reply[got..]).unwrap();
    assert_eq!(&reply, b"ok");
    s.read_exact(&mut reply[..1]).unwrap();
    assert_eq!(reply[0], b'!');
    observed
}
// A transport using the first slice on each call can observe how the
// client refills the vectored write window as earlier records drain.
fn windows(s: &mut (impl Read + Write), c: &Control) -> Vec<(usize, usize)> {
    checks::reply(s, b"x");
    c.stop.set(Stop::Zero);
    c.allowance.set(3);
    for byte in 0..130 {
        assert_eq!(s.write(&[byte]).unwrap(), 1);
    }
    c.allowance.set(usize::MAX);
    c.windows.replace(Some(Vec::new()));
    s.flush().unwrap();
    let log = c.windows.take().unwrap();
    let mut ack = [0];
    s.read_exact(&mut ack).unwrap();
    assert_eq!(&ack, b"!");
    log
}

fn exercise(
    client: &impl Client,
    cfg: &Arc<ServerConfig>,
    cases: &[Case],
) -> (Vec<Observation>, Vec<(usize, usize)>) {
    checks::exchange(
        |tcp| serve(tcp, cfg),
        |addr| {
            let c = Control::new();
            let mut s = open(client, addr, &c);
            let observed = cases.iter().map(|&case| trial(&mut s, &c, case)).collect();
            let log = windows(&mut s, &c);
            checks::reply(&mut s, b".");
            (observed, log)
        },
    )
    .1
}
pub(super) fn check(ca: &'static [u8], cfg: &Arc<ServerConfig>) {
    let mut cases = Vec::new();
    for op in [Op::Read, Op::Write, Op::Flush] {
        for input in [
            Input::Record,
            Input::Prefix(1),
            Input::Prefix(6),
            Input::Block,
            Input::Timeout,
        ] {
            for (first, initial, extra) in
                [(true, 0, 0), (false, 0, 0), (false, 3, 0), (false, 0, 3)]
            {
                cases.push(Case {
                    op,
                    input,
                    first,
                    initial,
                    extra,
                    stop: Stop::Block,
                });
            }
        }
    }
    let regular = cases.len();
    for op in [
        Op::Read,
        Op::Write,
        Op::Flush,
        Op::EmptyRead,
        Op::EmptyWrite,
    ] {
        for stop in [
            Stop::Zero,
            Stop::ZeroOnce,
            Stop::WriteError,
            Stop::FlushError,
        ] {
            for (initial, extra) in [(0, 0), (3, 0), (0, 3), (3, 3)] {
                cases.push(Case {
                    op,
                    input: Input::Record,
                    first: true,
                    initial,
                    extra,
                    stop,
                });
            }
        }
    }
    let (old, old_windows) = exercise(&Reference::new(Some(ca), false), cfg, &cases);
    let (new, new_windows) = exercise(&Candidate::new(Some(ca), false), cfg, &cases);
    for ((case, a), b) in cases.iter().zip(&old).zip(&new) {
        assert_eq!(a, b, "{case:?}");
    }
    assert_eq!(old.len(), new.len());
    assert_eq!(old_windows.len(), 130);
    assert_eq!(old_windows, new_windows);
    eprintln!("130 vectored write windows matched");
    eprintln!("{regular} duplex I/O comparisons passed");
    eprintln!("{} zero-write comparisons passed", cases.len() - regular);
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
        let c = Control::new();
        let mut a = open(&old, start(), &c);
        let mut b = open(&new, start(), &c);
        for (label, op, input, initial, stop) in [
            ("read", Op::Read, Input::Record, 0, Stop::Block),
            ("write", Op::Write, Input::Record, 3, Stop::Block),
            ("flush", Op::Flush, Input::Prefix(6), 0, Stop::Block),
            ("zero_read", Op::Read, Input::Record, 0, Stop::Zero),
            ("zero_write", Op::Write, Input::Record, 3, Stop::Zero),
            ("zero_flush", Op::Flush, Input::Record, 0, Stop::ZeroOnce),
        ] {
            let case = Case {
                op,
                input,
                first: false,
                initial,
                extra: 0,
                stop,
            };
            let expected = trial(&mut a, &c, case);
            bench::counter::compare(
                &format!("{name}_duplex_{label}"),
                32,
                || assert_eq!(trial(&mut a, &c, case), expected),
                || assert_eq!(trial(&mut b, &c, case), expected),
            );
        }
        checks::reply(&mut a, b".");
        checks::reply(&mut b, b".");
    });
}
