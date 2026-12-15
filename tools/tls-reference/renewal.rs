//! Compare TLS 1.2 ticket offers after renewal and interrupted handshakes.
//! The client and a real Rustls server exchange records entirely in memory.
use super::*;
use rustls::{HandshakeKind, ServerConnection, server::ProducesTickets};
use std::io;

#[derive(Debug)]
struct Policy {
    keys: Arc<dyn ProducesTickets>,
    lifetime: u32,
    empty: bool,
}
impl ProducesTickets for Policy {
    fn enabled(&self) -> bool {
        true
    }
    fn lifetime(&self) -> u32 {
        self.lifetime
    }
    fn encrypt(&self, plain: &[u8]) -> Option<Vec<u8>> {
        if self.empty {
            None
        } else {
            self.keys.encrypt(plain)
        }
    }
    fn decrypt(&self, cipher: &[u8]) -> Option<Vec<u8>> {
        self.keys.decrypt(cipher)
    }
}

pub(super) fn peer(
    base: &ServerConfig,
    keys: &Arc<dyn ProducesTickets>,
    lifetime: u32,
    empty: bool,
) -> Arc<ServerConfig> {
    let mut cfg = base.clone();
    cfg.session_storage = Arc::new(rustls::server::NoServerSessionStorage {});
    cfg.ticketer = Arc::new(Policy {
        keys: keys.clone(),
        lifetime,
        empty,
    });
    Arc::new(cfg)
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Fault {
    None,
    Delay,
    BadTag,
    BrokenWrite,
}

struct Peer {
    conn: ServerConnection,
    hello: Vec<u8>,
    flight: Vec<u8>,
    pos: usize,
    split: Option<usize>,
    fault: Fault,
    finished: bool,
}
impl Write for Peer {
    fn write(&mut self, data: &[u8]) -> io::Result<usize> {
        if self.finished {
            match self.fault {
                Fault::BrokenWrite => return Err(io::ErrorKind::BrokenPipe.into()),
                Fault::BadTag => return Ok(data.len()), // sink the alert
                _ => (),
            }
        }
        let n = self.conn.read_tls(&mut &data[..])?;
        if self.flight.is_empty() {
            self.hello.extend_from_slice(&data[..n]);
        }
        self.conn.process_new_packets().map_err(io::Error::other)?;
        Ok(n)
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

const EXPIRE: Duration = Duration::from_millis(2100);

impl Read for Peer {
    fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
        if self.pos == self.flight.len() {
            self.flight.clear();
            self.pos = 0;
            while self.conn.wants_write() {
                self.conn.write_tls(&mut self.flight)?;
            }
            // Separate NewSessionTicket from ChangeCipherSpec and Finished.
            let mut start = 0;
            while start < self.flight.len() {
                let r = &self.flight[start..];
                if r[0] == 20 {
                    self.finished = true;
                    match self.fault {
                        Fault::Delay => self.split = Some(start),
                        Fault::BadTag => *self.flight.last_mut().unwrap() ^= 1,
                        _ => (),
                    }
                    break;
                }
                start += 5 + usize::from(u16::from_be_bytes([r[3], r[4]]));
            }
        }
        if self.split == Some(self.pos) {
            self.split = None;
            std::thread::sleep(EXPIRE);
        }
        let end = self.split.unwrap_or(self.flight.len());
        let n = (&self.flight[self.pos..end]).read(out)?;
        self.pos += n;
        Ok(n)
    }
}

#[derive(Debug, PartialEq)]
enum Offer {
    Empty,
    Reused,
    New,
}
#[derive(Debug, PartialEq)]
struct Observation {
    offer: Offer,
    kind: HandshakeKind,
    error: Option<io::ErrorKind>,
}

fn attempt(
    client: &impl Client,
    cfg: &Arc<ServerConfig>,
    fault: Fault,
    last: &mut Vec<u8>,
) -> Observation {
    let mut io = Peer {
        conn: ServerConnection::new(cfg.clone()).unwrap(),
        hello: Vec::new(),
        flight: Vec::new(),
        pos: 0,
        split: None,
        fault,
        finished: false,
    };
    let result = client
        .open("localhost", &mut io)
        .and_then(|mut s| s.flush());
    let error = result.err().map(|e| e.kind());
    assert_eq!(
        error,
        match fault {
            Fault::BrokenWrite => Some(io::ErrorKind::BrokenPipe),
            Fault::BadTag => Some(io::ErrorKind::InvalidData),
            _ => None,
        }
    );
    assert!(io.finished);
    if error.is_none() {
        assert!(!io.conn.is_handshaking());
    }
    let bytes = tickets::extension(&io.hello, 35).unwrap();
    let offer = if bytes.is_empty() {
        Offer::Empty
    } else if bytes == last.as_slice() {
        Offer::Reused
    } else {
        Offer::New
    };
    last.clear();
    last.extend_from_slice(bytes);
    Observation {
        offer,
        kind: io.conn.handshake_kind().unwrap(),
        error,
    }
}

fn sequence<C: Client>(ca: &'static [u8]) -> Vec<Observation> {
    use Fault::*;
    let keys = rustls::crypto::aws_lc_rs::Ticketer::new().unwrap();
    let base = server(&version::TLS12);
    let issue = peer(&base, &keys, 60, false);
    let empty = peer(&base, &keys, 0, true);
    let short = peer(&base, &keys, 1, false);
    let zero = peer(&base, &keys, 0, false);
    let max = peer(&base, &keys, u32::MAX, false);
    let other = peer(
        &base,
        &rustls::crypto::aws_lc_rs::Ticketer::new().unwrap(),
        60,
        false,
    );
    let client = C::new(Some(ca), true);
    let mut last = Vec::new();
    let mut observed = Vec::new();
    let mut run = |cfg, fault| observed.push(attempt(&client, cfg, fault, &mut last));
    run(&empty, None);
    run(&issue, None);
    run(&issue, None);
    run(&empty, None);
    run(&issue, None);
    run(&issue, BrokenWrite);
    run(&issue, None);
    run(&issue, BadTag);
    run(&issue, None);
    run(&other, None);
    run(&other, None);
    run(&max, None);
    run(&zero, None);
    // Expire a previously saved ticket while a separate handshake is
    // blocked between receipt of a short-lived ticket and authentication.
    let expired = C::new(Some(ca), true);
    let mut prior = Vec::new();
    let initial = attempt(&expired, &short, None, &mut prior);
    run(&short, Delay);
    run(&issue, None);
    observed.push(initial);
    observed.push(attempt(&expired, &issue, None, &mut prior));
    observed
}

pub(super) fn check(ca: &'static [u8]) {
    let (old, new) = std::thread::scope(|scope| {
        let old = scope.spawn(|| sequence::<Reference>(ca));
        let new = sequence::<Candidate>(ca);
        (old.join().unwrap(), new)
    });
    assert_eq!(old.len(), new.len());
    for (i, (a, b)) in old.iter().zip(&new).enumerate() {
        assert_eq!(a, b, "TLS 1.2 renewal step {i}");
    }
    eprintln!("{} TLS 1.2 renewal comparisons passed", old.len());
}
