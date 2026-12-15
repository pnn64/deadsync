//! Deliver adjacent application records in one controlled transport read.
use super::*;
use std::cell::Cell;
use std::io::{self, IoSlice};

const PART: usize = 32;
const MAX: usize = 32;

#[derive(Clone, Copy)]
enum Input {
    Pass,
    Group(usize, usize),
    Close,
    Response { left: usize, first: usize },
    Block,
}

struct Control {
    input: Cell<Input>,
    reads: Cell<usize>,
    sizes: Cell<[u16; 20]>,
    sent: Cell<usize>,
}
impl Control {
    fn new() -> Self {
        Self {
            input: Cell::new(Input::Pass),
            reads: Cell::new(0),
            sizes: Cell::default(),
            sent: Cell::new(0),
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
            Input::Response { left, first } => {
                let mut sizes = c.sizes.get();
                sizes[c.reads.get() - 1] = out.len().try_into().unwrap();
                c.sizes.set(sizes);
                let n = left.min(first).min(out.len());
                self.0.read_exact(&mut out[..n])?;
                c.input.set(if n == left {
                    Input::Block
                } else {
                    Input::Response {
                        left: left - n,
                        first: usize::MAX,
                    }
                });
                Ok(n)
            }
            Input::Block => Err(io::ErrorKind::WouldBlock.into()),
            group @ (Input::Group(..) | Input::Close) => {
                // All application records have the same size. Read the
                // first header to determine this cipher's record overhead.
                self.0.read_exact(&mut out[..5])?;
                let record = 5 + usize::from(u16::from_be_bytes([out[3], out[4]]));
                let end = match group {
                    Input::Group(count, extra) => record * count + extra,
                    Input::Close => 2 * record + (record - PART) + 2,
                    _ => unreachable!(),
                };
                self.0.read_exact(&mut out[5..end])?;
                c.input.set(Input::Block);
                Ok(end)
            }
        }
    }
}
impl Write for Gate<'_> {
    fn write(&mut self, data: &[u8]) -> io::Result<usize> {
        let n = self.0.write(data)?;
        self.1.sent.set(self.1.sent.get() + n);
        Ok(n)
    }
    fn flush(&mut self) -> io::Result<()> {
        self.0.flush()
    }
}

fn serve(tcp: TcpStream, cfg: &Arc<ServerConfig>) {
    let mut s = tls(tcp, cfg);
    let mut cmd = [0];
    s.read_exact(&mut cmd).unwrap();
    assert_eq!(cmd, [b'p']);
    checks::reply(&mut s, b"r");
    loop {
        s.read_exact(&mut cmd).unwrap();
        if cmd[0] == 0 {
            break;
        }
        if cmd[0] == 254 {
            s.read_exact(&mut cmd).unwrap();
            let block = [0x5a; 16384];
            for &size in RESPONSES[usize::from(cmd[0])] {
                s.conn.writer().write_all(&block[..size]).unwrap();
            }
            s.flush().unwrap();
            continue;
        }
        if cmd[0] == 255 {
            for i in 0..2 {
                s.conn.writer().write_all(&[i; PART]).unwrap();
            }
            s.conn.send_close_notify();
            s.flush().unwrap();
            break;
        }
        let count = cmd[0] & 0x7f;
        for i in 0..count {
            if i == 1 && cmd[0] & 0x80 != 0 {
                s.conn.refresh_traffic_keys().unwrap();
            }
            s.conn.writer().write_all(&[i; PART]).unwrap();
        }
        s.flush().unwrap();
        s.read_exact(&mut cmd).unwrap();
        assert_eq!(cmd, [b'!']);
    }
}

fn open<'a, C: Client>(client: &'a C, addr: SocketAddr, c: &'a Control) -> impl Read + Write {
    let mut s = client.open("localhost", Gate(dial(addr), c)).unwrap();
    // StreamOwned and the native connection both use Write's default.
    let bufs = [
        IoSlice::new(&[]),
        IoSlice::new(b"p"),
        IoSlice::new(b"unused"),
    ];
    assert_eq!(s.write_vectored(&bufs).unwrap(), 1);
    s.flush().unwrap();
    let mut r = [0];
    s.read_exact(&mut r).unwrap();
    assert_eq!(&r, b"r");
    s
}

#[derive(Clone, Copy, Debug)]
struct Case {
    count: usize,
    prefix: usize,
    capacity: usize,
    update: bool,
}
fn trial(s: &mut (impl Read + Write), c: &Control, case: Case) -> (usize, usize, usize, usize) {
    let Case {
        count,
        prefix,
        capacity,
        update,
    } = case;
    checks::reply(s, &[count as u8 | if update { 0x80 } else { 0 }]);
    c.input.set(Input::Group(
        count - usize::from(prefix > 0),
        prefix + if update { 27 } else { 0 },
    ));
    c.reads.set(0);
    c.sent.set(0);
    let mut data = [0; MAX * PART];
    let first = s.read(&mut data[..capacity]).unwrap();
    // A KeyUpdate in the same read must be processed before this write,
    // including when the caller only requested one plaintext byte.
    checks::reply(s, b"!");
    let sent = c.sent.get();
    let ready = (count - usize::from(prefix > 0)) * PART;
    let second = if first < ready {
        s.read(&mut data[first..ready]).unwrap()
    } else {
        0
    };
    let reads = c.reads.get();
    c.input.set(Input::Pass);
    s.read_exact(&mut data[first + second..count * PART])
        .unwrap();
    for (i, p) in data[..count * PART]
        .as_chunks::<PART>()
        .0
        .iter()
        .enumerate()
    {
        assert_eq!(p, &[i as u8; PART]);
    }
    (first, second, sent, reads)
}
fn exercise(
    client: &impl Client,
    cfg: &Arc<ServerConfig>,
    cases: &[Case],
) -> Vec<(usize, usize, usize, usize)> {
    checks::exchange(
        |tcp| serve(tcp, cfg),
        |addr| {
            let c = Control::new();
            let mut s = open(client, addr, &c);
            let observed = cases.iter().map(|&case| trial(&mut s, &c, case)).collect();
            checks::reply(&mut s, &[255]);
            c.input.set(Input::Close);
            c.reads.set(0);
            let mut data = [0; 2 * PART];
            assert_eq!(s.read(&mut data[..1]).unwrap(), 1);
            assert_eq!(s.read(&mut data[1..]).unwrap(), 2 * PART - 1);
            assert_eq!(&data[..PART], [0; PART]);
            assert_eq!(&data[PART..], [1; PART]);
            assert_eq!(s.read(&mut data).unwrap(), 0);
            assert_eq!(c.reads.get(), 1);
            observed
        },
    )
    .1
}
// Force identical deliveries even when the kernel would split a read.
// Each layout starts on an empty stream buffer. Reuse the connection so
// the previous response may have grown the underlying allocation.
const RESPONSES: &[&[usize]] = &[
    &[16384, 16384],
    &[3000, 3000],
    &[4096, 2048, 2048],
    &[8192, 128, 8192],
    &[4096, 4096, 4096, 4096],
    &[16000, 2048, 512],
    &[4000, 64, 32, 8000],
    &[1, 8191, 16384, 1],
    &[4067, 4074, 8163, 8170],
    &[16384, 2000, 32, 1],
];

#[derive(Debug, PartialEq, Eq)]
struct Reads {
    transport: [u16; 20],
    application: [u16; 12],
}

fn response(
    s: &mut (impl Read + Write),
    c: &Control,
    index: usize,
    first: usize,
    capacity: usize,
) -> Reads {
    let parts = RESPONSES[index];
    c.sent.set(0);
    checks::reply(s, &[254, index as u8]);
    // The request and response use the same record overhead.
    let total: usize = parts.iter().sum();
    let left = total + parts.len() * (c.sent.get() - 2);
    c.reads.set(0);
    c.sizes.set([0; 20]);
    c.input.set(Input::Response { left, first });
    let mut application = [0; 12];
    let mut data = [0; 32768];
    let mut offset = 0;
    for (i, size) in application.iter_mut().enumerate() {
        let end = if i == 0 { capacity.min(total) } else { total };
        let n = s.read(&mut data[offset..end]).unwrap();
        assert!(n > 0 || end == 0);
        *size = n as u16;
        offset += n;
        if offset == total {
            break;
        }
    }
    assert_eq!(offset, total);
    assert!(data[..total].iter().all(|&b| b == 0x5a));
    assert!(matches!(c.input.get(), Input::Block));
    c.input.set(Input::Pass);
    Reads {
        transport: c.sizes.get(),
        application,
    }
}

fn responses(client: &impl Client, cfg: &Arc<ServerConfig>) -> Vec<Reads> {
    checks::exchange(
        |tcp| serve(tcp, cfg),
        |addr| {
            let c = Control::new();
            let mut s = open(client, addr, &c);
            let mut results = Vec::new();
            for index in 0..RESPONSES.len() {
                for first in [usize::MAX, 1, 4, 5, 127, 4095] {
                    for capacity in [32768, 0, 1, 4096] {
                        results.push(response(&mut s, &c, index, first, capacity));
                    }
                }
            }
            checks::reply(&mut s, &[0]);
            results
        },
    )
    .1
}

pub(super) fn check(ca: &'static [u8], cfg: &Arc<ServerConfig>, tls13: bool) {
    let old = responses(&Reference::new(Some(ca), false), cfg);
    let new = responses(&Candidate::new(Some(ca), false), cfg);
    assert_eq!(old.len(), new.len());
    for (i, (a, b)) in old.iter().zip(&new).enumerate() {
        assert_eq!(a, b, "response {i}, records {:?}", RESPONSES[i / 24]);
    }
    eprintln!("{} response read comparisons passed", old.len());
    let mut cases = Vec::new();
    for count in [2, 3, 8, MAX] {
        for prefix in [0, 1, 4, 5, 6, 24] {
            for capacity in [MAX * PART, 0, 1, PART - 1, PART, PART + 1] {
                cases.push(Case {
                    count,
                    prefix,
                    capacity,
                    update: false,
                });
                if tls13 && prefix == 0 {
                    cases.push(Case {
                        count,
                        prefix,
                        capacity,
                        update: true,
                    });
                }
            }
        }
    }
    let old = exercise(&Reference::new(Some(ca), false), cfg, &cases);

    let new = exercise(&Candidate::new(Some(ca), false), cfg, &cases);
    for ((case, a), b) in cases.iter().zip(&old).zip(&new) {
        assert_eq!(a, b, "{case:?}");
    }
    eprintln!("{} coalesced read comparisons passed", cases.len() + 1);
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
        for (label, count, capacity, update) in [
            ("2", 2, MAX * PART, false),
            ("8", 8, MAX * PART, false),
            ("32", MAX, MAX * PART, false),
            ("short", 8, 1, false),
            ("update", 8, 1, true),
        ] {
            if update && name != "tls13" {
                continue;
            }
            let case = Case {
                count,
                prefix: 0,
                capacity,
                update,
            };
            let expected = trial(&mut a, &c, case);
            bench::counter::compare(
                &format!("{name}_coalesced_{label}"),
                32,
                || assert_eq!(trial(&mut a, &c, case), expected),
                || assert_eq!(trial(&mut b, &c, case), expected),
            );
        }
        for (label, index) in [("full", 0), ("pair", 1), ("mixed", 7)] {
            let expected = response(&mut a, &c, index, usize::MAX, 32768);
            bench::counter::compare(
                &format!("{name}_response_{label}"),
                32,
                || assert_eq!(response(&mut a, &c, index, usize::MAX, 32768), expected),
                || assert_eq!(response(&mut b, &c, index, usize::MAX, 32768), expected),
            );
        }
        checks::reply(&mut a, &[0]);
        checks::reply(&mut b, &[0]);
    });
}
