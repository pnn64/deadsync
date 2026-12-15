//! I/O retries during negotiation and after a terminal protocol error.
mod closing;
use super::*;
use std::cell::Cell;
use std::io::{self, ErrorKind};

#[derive(Clone, Copy, Debug)]
enum Input {
    Pass,
    Failure(bool),
    Closing(usize, bool),
    Block,
    Eof,
    Reset,
    Interrupted,
}

#[derive(Default, Debug, Clone, Copy, PartialEq, Eq)]
struct Calls {
    reads: usize,
    writes: usize,
    sent: usize,
    flushes: usize,
}

#[derive(Clone, Copy, Debug)]
enum Output {
    Pass,
    Short,
    Zero,
    Block,
    Broken,
}

struct Control {
    output: Cell<Output>,
    input: Cell<Input>,
    calls: Cell<Calls>,
    fail_flush: Cell<bool>,
}
impl Control {
    fn new() -> Self {
        Self {
            output: Cell::new(Output::Pass),
            input: Cell::new(Input::Pass),
            calls: Cell::default(),
            fail_flush: Cell::new(false),
        }
    }
}

struct Transport<'a>(TcpStream, &'a Control);
impl Read for Transport<'_> {
    fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
        let c = self.1;
        let mut calls = c.calls.get();
        calls.reads += 1;
        c.calls.set(calls);
        match c.input.get() {
            Input::Pass => self.0.read(out),
            Input::Closing(records, split) => {
                let mut n = 0;
                let count = if split { 1 } else { records };
                for _ in 0..count {
                    self.0.read_exact(&mut out[n..n + 5])?;
                    let start = n + 5;
                    n = start + usize::from(u16::from_be_bytes([out[n + 3], out[n + 4]]));
                    self.0.read_exact(&mut out[start..n])?;
                }
                c.input.set(if count < records {
                    Input::Closing(records - count, false)
                } else {
                    Input::Eof
                });
                Ok(n)
            }
            Input::Failure(prefix) => {
                let mut n = 0;
                if prefix {
                    self.0.read_exact(&mut out[..5])?;
                    n = 5 + usize::from(u16::from_be_bytes([out[3], out[4]]));
                    self.0.read_exact(&mut out[5..n])?;
                }
                // Same invalid content type as the initial alert checks.
                out[n] = 0;
                c.input.set(Input::Block);
                Ok(n + 1)
            }
            Input::Block => Err(ErrorKind::WouldBlock.into()),
            Input::Eof => Ok(0),
            Input::Reset => Err(ErrorKind::ConnectionReset.into()),
            Input::Interrupted => {
                c.input.set(Input::Block);
                Err(ErrorKind::Interrupted.into())
            }
        }
    }
}
impl Write for Transport<'_> {
    fn write(&mut self, data: &[u8]) -> io::Result<usize> {
        let mut calls = self.1.calls.get();
        calls.writes += 1;
        self.1.calls.set(calls);
        match self.1.input.get() {
            Input::Pass => return self.0.write(data),
            // Let an accepted application write discover the error on its
            // input poll while the ciphertext is still queued.
            Input::Failure(_) => return Err(ErrorKind::WouldBlock.into()),
            _ => {}
        }
        let n = match self.1.output.get() {
            Output::Pass => data.len(),
            Output::Short => 1,
            Output::Zero => 0,
            Output::Block => return Err(ErrorKind::WouldBlock.into()),
            Output::Broken => return Err(ErrorKind::BrokenPipe.into()),
        };
        calls.sent += n;
        self.1.calls.set(calls);
        Ok(n)
    }
    fn flush(&mut self) -> io::Result<()> {
        let mut calls = self.1.calls.get();
        calls.flushes += 1;
        self.1.calls.set(calls);
        if self.1.fail_flush.get() {
            return Err(ErrorKind::BrokenPipe.into());
        }
        self.0.flush()
    }
}

fn open<'a>(
    client: &'a impl Client,
    cfg: &'a Arc<ServerConfig>,
    c: &'a Control,
    prefix: bool,
) -> impl Read + Write + 'a {
    checks::exchange(
        |tcp| {
            let mut s = tls(tcp, cfg);
            s.read_exact(&mut [0]).unwrap();
            checks::reply(&mut s, b"r");
            if prefix {
                s.read_exact(&mut [0]).unwrap();
                checks::reply(&mut s, b"ok");
            }
        },
        |addr| {
            let mut s = client.open("localhost", Transport(dial(addr), c)).unwrap();
            checks::reply(&mut s, b"p");
            let mut ready = [0];
            s.read_exact(&mut ready).unwrap();
            assert_eq!(ready, *b"r");
            if prefix {
                checks::reply(&mut s, b"q");
            }
            c.input.set(Input::Failure(prefix));
            c.calls.set(Calls::default());
            s
        },
    )
    .1
}

#[derive(Debug, Clone, Copy)]
enum Op {
    Read,
    EmptyRead,
    Write,
    EmptyWrite,
    Flush,
}

fn invoke(s: &mut (impl Read + Write), op: Op, data: &mut [u8; 1]) -> io::Result<usize> {
    match op {
        Op::Read => s.read(data),
        Op::EmptyRead => s.read(&mut []),
        Op::Write => s.write(b"more"),
        Op::EmptyWrite => s.write(&[]),
        Op::Flush => s.flush().map(|_| 0),
    }
}

#[derive(Debug, PartialEq, Eq)]
struct Observation {
    result: Result<usize, (ErrorKind, String)>,
    data: [u8; 1],
    calls: Calls,
}
fn exercise(
    client: &impl Client,
    cfg: &Arc<ServerConfig>,
    prefix: bool,
    first: Op,
    output: Output,
) -> Vec<Observation> {
    let c = Control::new();
    let mut s = open(client, cfg, &c, prefix);
    let mut run = |op| {
        let mut data = [0];
        let result = invoke(&mut s, op, &mut data).map_err(|e| (e.kind(), e.to_string()));
        Observation {
            result,
            data,
            calls: c.calls.take(),
        }
    };
    c.output.set(output);
    let mut observations = vec![run(first)];
    c.output.set(Output::Pass);
    for op in [
        Op::Write,
        Op::EmptyWrite,
        Op::Flush,
        Op::EmptyRead,
        Op::Read,
        Op::Read,
        Op::Read,
    ] {
        observations.push(run(op));
    }
    for input in [Input::Reset, Input::Interrupted, Input::Eof, Input::Block] {
        c.input.set(input);
        observations.push(run(Op::Read));
        observations.push(run(Op::EmptyRead));
    }
    c.fail_flush.set(true);
    observations.push(run(Op::Flush));
    observations.push(run(Op::Read));
    observations
}

// Freeze the transport after the peer rejection so a racing TCP reset
// cannot mask the protocol error returned to the next caller.
fn certificate(client: &impl Client, cfg: &Arc<ServerConfig>, name: &str) -> String {
    checks::exchange(
        |tcp| {
            let mut s = tls(tcp, cfg);
            assert!(s.read(&mut [0]).is_err());
        },
        |addr| {
            let c = Control::new();
            let mut s = client.open(name, Transport(dial(addr), &c)).unwrap();
            let e = s.write(b"x").unwrap_err();
            assert_eq!(e.kind(), ErrorKind::InvalidData);
            let message = e.to_string();
            c.input.set(Input::Block);
            for op in OPS {
                let err = invoke(&mut s, op, &mut [0]).unwrap_err();
                assert_eq!(err.kind(), ErrorKind::InvalidData);
                assert_eq!(err.to_string(), message);
            }
            message
        },
    )
    .1
}

pub(super) fn check(ca: &'static [u8], cfg: &Arc<ServerConfig>) {
    let old = Reference::new(Some(ca), false);
    let new = Candidate::new(Some(ca), false);
    let wrong = "not-localhost.invalid";
    assert_eq!(certificate(&old, cfg, wrong), certificate(&new, cfg, wrong));
    assert_eq!(
        certificate(&Reference::new(None, false), cfg, "localhost"),
        certificate(&Candidate::new(None, false), cfg, "localhost")
    );
    let mut count = 0;
    for prefix in [false, true] {
        for first in [Op::Read, Op::EmptyRead, Op::Write, Op::EmptyWrite] {
            for output in [
                Output::Pass,
                Output::Short,
                Output::Zero,
                Output::Block,
                Output::Broken,
            ] {
                let expected = exercise(&old, cfg, prefix, first, output);
                let actual = exercise(&new, cfg, prefix, first, output);
                assert_eq!(expected.len(), actual.len());
                for (i, (a, b)) in expected.iter().zip(&actual).enumerate() {
                    assert_eq!(a, b, "prefix={prefix} {first:?} {output:?} step {i}");
                }
                count += expected.len();
            }
        }
    }
    eprintln!("{count} terminal I/O comparisons passed");
    closing::check(ca, cfg);
}

#[cfg(any(windows, all(target_os = "linux", target_arch = "x86_64")))]
pub(super) fn measure(name: &str, ca: &'static [u8], cfg: &Arc<ServerConfig>) {
    let old = Reference::new(Some(ca), false);
    let new = Candidate::new(Some(ca), false);
    let ac = Control::new();
    let bc = Control::new();
    let a = open(&old, cfg, &ac, false);
    let b = open(&new, cfg, &bc, false);
    measure_calls(name, a, b);
}

#[cfg(any(windows, all(target_os = "linux", target_arch = "x86_64")))]
pub(super) fn measure_initial() {
    fn attempt(client: &impl Client) {
        let c = Initial::new();
        let mut s = client.open("localhost", &c).unwrap();
        c.next.set(Poll::Data(PEER_ALERT));
        let err = std::hint::black_box(s.flush()).unwrap_err();
        assert_eq!(err.kind(), ErrorKind::InvalidData);
        assert_eq!(c.hellos.get(), 1);
    }
    let old = Reference::new(None, false);
    let new = Candidate::new(None, false);
    bench::counter::compare("initial_alert", 16, || attempt(&old), || attempt(&new));
    let ac = Initial::new();
    let bc = Initial::new();
    ac.next.set(Poll::Data(&[0]));
    bc.next.set(Poll::Data(&[0]));
    let a = old.open("localhost", &ac).unwrap();
    let b = new.open("localhost", &bc).unwrap();
    measure_calls("initial", a, b);
}

#[cfg(any(windows, all(target_os = "linux", target_arch = "x86_64")))]
fn measure_calls(name: &str, mut a: impl Read + Write, mut b: impl Read + Write) {
    let err = a.read(&mut [0]).unwrap_err();
    assert_eq!(err.kind(), ErrorKind::InvalidData);
    assert_eq!(err.to_string(), b.read(&mut [0]).unwrap_err().to_string());
    for (label, op) in [
        ("read", Op::Read),
        ("write", Op::Write),
        ("flush", Op::Flush),
    ] {
        fn run(s: &mut (impl Read + Write), op: Op) {
            let e = invoke(s, op, &mut [0]).unwrap_err();
            assert_eq!(std::hint::black_box(e).kind(), ErrorKind::InvalidData);
        }
        bench::counter::compare(
            &format!("{name}_failed_{label}"),
            4096,
            || run(&mut a, op),
            || run(&mut b, op),
        );
    }
}

// The initial flight is independent of the negotiated protocol. Supply
// exactly one transport result per poll after the ClientHello.
#[derive(Clone, Copy, Debug)]
enum Poll {
    Data(&'static [u8]),
    Error(ErrorKind),
    Eof,
}
struct Initial {
    next: Cell<Poll>,
    calls: Cell<Calls>,
    output: Cell<Output>,
    hellos: Cell<usize>,
    fail_second_flush: Cell<bool>,
}
impl Initial {
    fn new() -> Self {
        Self {
            next: Cell::new(Poll::Error(ErrorKind::WouldBlock)),
            calls: Cell::default(),
            output: Cell::new(Output::Pass),
            hellos: Cell::new(0),
            fail_second_flush: Cell::new(false),
        }
    }
}
impl Read for &Initial {
    fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
        let mut calls = self.calls.get();
        calls.reads += 1;
        self.calls.set(calls);
        match self.next.replace(Poll::Error(ErrorKind::WouldBlock)) {
            Poll::Data(bytes) => {
                out[..bytes.len()].copy_from_slice(bytes);
                Ok(bytes.len())
            }
            Poll::Error(kind) => Err(kind.into()),
            Poll::Eof => Ok(0),
        }
    }
}
impl Write for &Initial {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        let mut calls = self.calls.get();
        calls.writes += 1;
        self.calls.set(calls);
        if bytes[0] == 22 {
            self.hellos.set(self.hellos.get() + 1);
            return Ok(bytes.len());
        }
        let n = match self.output.get() {
            Output::Pass => bytes.len(),
            Output::Short => 1,
            Output::Zero => 0,
            Output::Block => return Err(ErrorKind::WouldBlock.into()),
            Output::Broken => return Err(ErrorKind::BrokenPipe.into()),
        };
        calls.sent += n;
        self.calls.set(calls);
        Ok(n)
    }
    fn flush(&mut self) -> io::Result<()> {
        let mut calls = self.calls.get();
        calls.flushes += 1;
        self.calls.set(calls);
        if calls.flushes == 2 && self.fail_second_flush.replace(false) {
            return Err(ErrorKind::BrokenPipe.into());
        }
        Ok(())
    }
}
const PEER_ALERT: &[u8] = &[21, 3, 3, 0, 2, 2, 40];
const OPS: [Op; 5] = [
    Op::Read,
    Op::EmptyRead,
    Op::Write,
    Op::EmptyWrite,
    Op::Flush,
];

fn sequence(client: &impl Client, initial: Poll, first: Op, output: Output) -> Vec<Observation> {
    let c = Initial::new();
    let mut s = client.open("localhost", &c).unwrap();
    let mut observations = Vec::new();
    let mut run = |op, step| {
        c.next.set(step);
        let mut data = [0];
        let result = invoke(&mut s, op, &mut data).map_err(|e| (e.kind(), e.to_string()));
        observations.push(Observation {
            result,
            data,
            calls: c.calls.take(),
        });
    };
    c.output.set(output);
    c.fail_second_flush.set(matches!(
        (initial, output),
        (Poll::Data([21, 3, 3]), Output::Broken)
    ));
    run(first, initial);
    let next = match initial {
        Poll::Data([21, 3, 3]) => Poll::Data(&PEER_ALERT[3..]),
        Poll::Eof | Poll::Error(_) => Poll::Data(PEER_ALERT),
        _ => Poll::Error(ErrorKind::WouldBlock),
    };
    run(first, next);
    c.output.set(Output::Pass);
    run(first, Poll::Error(ErrorKind::WouldBlock));
    for op in OPS {
        for step in [
            Poll::Error(ErrorKind::WouldBlock),
            Poll::Error(ErrorKind::ConnectionReset),
            Poll::Error(ErrorKind::Interrupted),
            Poll::Eof,
        ] {
            run(op, step);
        }
    }
    assert_eq!(c.hellos.get(), 1);
    observations
}

pub(super) fn initial() {
    let old = Reference::new(None, false);
    let new = Candidate::new(None, false);
    let mut count = 0;
    for initial in [
        Poll::Data(PEER_ALERT),
        Poll::Data(&[0]),
        Poll::Data(&[22, 2, 3]),
        Poll::Data(&PEER_ALERT[..3]),
        Poll::Error(ErrorKind::ConnectionReset),
        Poll::Error(ErrorKind::InvalidData),
        Poll::Eof,
    ] {
        for first in OPS {
            let outputs: &[Output] = match initial {
                Poll::Data([0] | [22, 2, 3]) => &[
                    Output::Pass,
                    Output::Short,
                    Output::Zero,
                    Output::Block,
                    Output::Broken,
                ],
                Poll::Data([21, 3, 3]) => &[Output::Pass, Output::Broken],
                _ => &[Output::Pass],
            };
            for &output in outputs {
                let a = sequence(&old, initial, first, output);
                let b = sequence(&new, initial, first, output);
                assert_eq!(a.len(), b.len());
                for (i, (x, y)) in a.iter().zip(&b).enumerate() {
                    assert_eq!(x, y, "{initial:?} {first:?} {output:?} step {i}");
                }
                count += a.len();
            }
        }
    }
    eprintln!("{count} initial failure comparisons passed");
}

// Compare the socket calls as well as the application results when a
// transport accepts a prefix of ClientHello and then returns zero.
struct Hello<'a> {
    control: &'a Initial,
    left: usize,
    zeros: usize,
    after: &'a [Result<usize, ErrorKind>],
    suffix: Vec<u8>,
    done: bool,
}
impl Write for Hello<'_> {
    fn write(&mut self, data: &[u8]) -> io::Result<usize> {
        let mut calls = self.control.calls.get();
        calls.writes += 1;
        assert!(!self.done, "second ClientHello");
        if self.suffix.is_empty() {
            assert_eq!(data[0], 22);
            self.suffix.extend_from_slice(data);
        }
        assert_eq!(data, self.suffix, "changed ClientHello suffix");
        let n = if self.left != 0 {
            let n = self.left.min(data.len());
            self.left -= n;
            n
        } else if self.zeros != 0 {
            self.zeros -= 1;
            0
        } else if let Some((step, rest)) = self.after.split_first() {
            self.after = rest;
            (*step)?.min(data.len())
        } else {
            data.len()
        };
        self.suffix.drain(..n);
        self.done = self.suffix.is_empty();
        calls.sent += n;
        self.control.calls.set(calls);
        Ok(n)
    }
    fn flush(&mut self) -> io::Result<()> {
        let mut io = self.control;
        io.flush()
    }
}
impl Read for Hello<'_> {
    fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
        assert!(self.done, "read with pending ClientHello");
        let mut io = self.control;
        io.read(out)
    }
}
fn stalled(
    client: &impl Client,
    left: usize,
    zeros: usize,
    first: Op,
    next: Op,
    after: &[Result<usize, ErrorKind>],
) -> Vec<Observation> {
    let c = Initial::new();
    let mut io = Hello {
        control: &c,
        left,
        zeros,
        after,
        suffix: Vec::new(),
        done: false,
    };
    let mut s = client.open("localhost", &mut io).unwrap();
    let mut observations = Vec::new();
    for (i, op) in [first, next, Op::Flush, Op::Flush, Op::Read]
        .into_iter()
        .enumerate()
    {
        if i == 3 {
            c.next.set(Poll::Data(PEER_ALERT));
        }
        let mut data = [0];
        let result = invoke(&mut s, op, &mut data).map_err(|e| (e.kind(), e.to_string()));
        observations.push(Observation {
            result,
            data,
            calls: c.calls.take(),
        });
    }
    drop(s);
    assert!(io.done);
    observations
}
pub(super) fn zero_hello() {
    let old = Reference::new(None, false);
    let new = Candidate::new(None, false);
    let mut count = 0;
    for left in [0, 3, 12, 100] {
        for zeros in 1..=5 {
            for first in OPS {
                for next in OPS {
                    let a = stalled(&old, left, zeros, first, next, &[]);
                    let b = stalled(&new, left, zeros, first, next, &[]);
                    assert_eq!(a, b, "prefix {left}, {zeros} zeros, {first:?}, {next:?}");
                    count += a.len();
                }
            }
        }
    }
    use ErrorKind::{Interrupted, WouldBlock, WriteZero};
    for steps in [
        &[Err(WriteZero)][..],
        &[Err(WouldBlock)],
        &[Ok(3), Err(WouldBlock)],
        &[Ok(0), Err(Interrupted)],
        &[Ok(0), Ok(2), Err(WouldBlock)],
    ] {
        for first in OPS {
            for next in OPS {
                let a = stalled(&old, 12, 1, first, next, steps);
                let b = stalled(&new, 12, 1, first, next, steps);
                assert_eq!(a, b, "steps {steps:?}, {first:?}, {next:?}");
                count += a.len();
            }
        }
    }
    eprintln!("{count} zero-byte ClientHello comparisons passed");
}
