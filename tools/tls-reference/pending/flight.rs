//! Accept application bytes while ServerHello is split, then interrupt
//! the final client flight or the first application record.
use super::*;
use std::cell::Cell;

#[derive(Default, Debug, PartialEq, Eq, Clone, Copy)]
struct Calls {
    writes: usize,
    flushes: usize,
    reads: usize,
    accepted: usize,
    slices: usize,
}
#[derive(Default)]
struct Control {
    calls: Cell<Calls>,
    open: Cell<bool>,
}
struct Socket<'a> {
    tcp: TcpStream,
    control: &'a Control,
    pauses: u8,
    pause_index: u8,
    next: usize,
    received: bool,
    skip: Option<usize>,
    stopped: bool,
    left: usize,
    error: Option<io::ErrorKind>,
}
impl Read for Socket<'_> {
    fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
        if self.pauses != 0 {
            if self.next == 0 {
                self.pauses -= 1;
                self.pause_index += 1;
                // The first pause accepts plaintext. A second pause defers
                // completion until the next call. A third allows two writes.
                if self.pause_index == 2 {
                    self.next = 1;
                    return Err(TimedOut.into());
                }
                return Err(WouldBlock.into());
            }
            let n = self.next.min(out.len());
            let n = self.tcp.read(&mut out[..n])?;
            self.next -= n;
            self.received |= n != 0;
            return Ok(n);
        }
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
impl Socket<'_> {
    fn send(&mut self, data: &[u8], slices: usize) -> io::Result<usize> {
        if !self.received || self.control.open.get() {
            return self.tcp.write(data);
        }
        // The TLS 1.3 Finished also has outer type 23. In the application
        // cases skip that one record before interrupting the next.
        if !self.stopped {
            if let Some(skip) = &mut self.skip
                && (data[0] != 23 || *skip > 0)
            {
                if data[0] == 23 {
                    *skip -= 1;
                }
                self.tcp.write_all(data)?;
                return Ok(data.len());
            }
            self.stopped = true;
        }
        let mut calls = self.control.calls.get();
        calls.writes += 1;
        calls.slices += slices;
        if self.left != 0 {
            let n = self.tcp.write(&data[..self.left.min(data.len())])?;
            self.left -= n;
            calls.accepted += n;
            self.control.calls.set(calls);
            return Ok(n);
        }
        self.control.calls.set(calls);
        match self.error.take() {
            Some(e) => Err(e.into()),
            None => Ok(0),
        }
    }
}
impl Write for Socket<'_> {
    fn write(&mut self, data: &[u8]) -> io::Result<usize> {
        self.send(data, 1)
    }
    fn write_vectored(&mut self, data: &[io::IoSlice<'_>]) -> io::Result<usize> {
        match data.first() {
            Some(part) if !part.is_empty() => self.send(part, data.len()),
            _ => Ok(0),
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

#[derive(Clone, Copy, Debug)]
struct Case {
    skip: Option<usize>,
    left: usize,
    error: Option<io::ErrorKind>,
    pauses: u8,
}
impl Case {
    fn socket(self, addr: SocketAddr, control: &Control) -> Socket<'_> {
        Socket {
            tcp: dial(addr),
            control,
            received: false,
            stopped: false,
            left: self.left,
            error: self.error,
            pauses: self.pauses,
            pause_index: 0,
            next: 3,
            skip: self.skip,
        }
    }
}
type Observation = (Result<usize, io::ErrorKind>, Calls);
fn run(
    client: &impl Client,
    cfg: &Arc<ServerConfig>,
    resumed: bool,
    case: Case,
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
            let mut s = client
                .open("localhost", case.socket(addr, &control))
                .unwrap();
            let mut expected = Vec::new();
            let mut obs = Vec::new();
            for i in 0..5 {
                let result = match i {
                    0 | 3 => s.write(&[i]),
                    1 if case.pauses == 3 => s.write(&[i]),
                    _ => s.flush().map(|_| 0),
                }
                .map_err(|e| e.kind());
                if result == Ok(1) {
                    expected.push(i);
                }
                obs.push((result, control.calls.take()));
            }
            assert_eq!(obs[0].0, Ok(1));
            assert!(obs.iter().any(|o| o.1.writes > 0));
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
fn cases(ca: &'static [u8], cfg: &Arc<ServerConfig>, tls12: bool, resumed: bool) {
    let old = Reference::new(Some(ca), resumed);
    let new = Candidate::new(Some(ca), resumed);
    if resumed {
        immediate(&old, cfg);
        immediate(&new, cfg);
    }
    let mut count = 0;
    for left in [0, 3, 12] {
        for skip in [None, Some(usize::from(!tls12))] {
            for error in [None, Some(io::ErrorKind::BrokenPipe), Some(WouldBlock)] {
                for pauses in [1, 2, 3] {
                    let case = Case {
                        left,
                        skip,
                        error,
                        pauses,
                    };
                    let a = run(&old, cfg, resumed, case);
                    let b = run(&new, cfg, resumed, case);
                    assert_eq!(a, b, "tls12={tls12} resumed={resumed} {case:?}");
                    count += a.len();
                }
            }
        }
    }
    eprintln!("{count} queued flight comparisons passed, tls12={tls12} resumed={resumed}");
}
pub(in super::super) fn check(ca: &'static [u8], cfg: &Arc<ServerConfig>, tls12: bool) {
    cases(ca, cfg, tls12, false);
    if tls12 {
        let keys = rustls::crypto::aws_lc_rs::Ticketer::new().unwrap();
        let tickets = renewal::peer(cfg, &keys, 60, false);
        cases(ca, &tickets, true, true);
    }
}

#[cfg(any(windows, all(target_os = "linux", target_arch = "x86_64")))]
pub(in super::super) fn attempt_queued(
    client: &impl Client,
    addr: SocketAddr,
    tls12: bool,
    application: bool,
) {
    let control = Control::default();
    let case = Case {
        left: 3,
        skip: application.then_some(usize::from(!tls12)),
        error: None,
        pauses: 1,
    };
    let mut s = client
        .open("localhost", case.socket(addr, &control))
        .unwrap();
    assert_eq!(s.write(b"p").unwrap(), 1);
    let calls = control.calls.get();
    assert_eq!((calls.writes, calls.accepted), (2, 3));
    control.open.set(true);
    s.flush().unwrap();
    let mut reply = [0];
    s.read_exact(&mut reply).unwrap();
    assert_eq!(reply, *b"r");
}
