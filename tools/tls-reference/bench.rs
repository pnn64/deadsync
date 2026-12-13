//! Only the client runs on the measured thread. Keep the loopback server
//! outside the Rust heap counters and check the negotiated handshake kind.
use super::*;
use rustls::HandshakeKind;
use std::thread;

#[cfg(feature = "allocations")]
#[path = "../serial-reference/allocations.rs"]
mod counter;
#[cfg(not(feature = "allocations"))]
#[path = "../serial-reference/cycles.rs"]
mod counter;

fn ping<const N: usize>(s: &mut (impl Read + Write)) {
    s.write_all(&[0x5a; N]).unwrap();
    s.flush().unwrap();
    let mut buf = [0; N];
    s.read_exact(&mut buf).unwrap();
    assert_eq!(buf, [0x5a; N]);
}

fn handshakes(label: &str, ca: &[u8], config: &Arc<ServerConfig>, resume: bool) {
    let (listener, addr) = listen();
    thread::scope(|scope| {
        scope.spawn(|| {
            for i in 0.. {
                let tcp = socket(listener.accept().unwrap().0);
                if tcp.peek(&mut [0]).unwrap() == 0 {
                    break;
                }
                let mut s = tls(tcp, config);
                let mut byte = [0];
                s.read_exact(&mut byte).unwrap();
                // Each side primes its own session cache once.
                let kind = if resume && i >= 2 {
                    HandshakeKind::Resumed
                } else {
                    HandshakeKind::Full
                };
                assert_eq!(s.conn.handshake_kind(), Some(kind));
                s.write_all(&byte).unwrap();
                s.flush().unwrap();
            }
        });
        let old = Reference::new(Some(ca), resume);
        let new = Candidate::new(Some(ca), resume);
        let run_old = || ping::<1>(&mut old.open("localhost", dial(addr)).unwrap());
        let run_new = || ping::<1>(&mut new.open("localhost", dial(addr)).unwrap());
        run_old();
        run_new();
        // A resumed TLS 1.3 handshake may receive more tickets than it
        // consumes. Track cache fill separately from steady-state growth.
        if resume {
            #[cfg(feature = "allocations")]
            {
                let fill = format!("{label}_fill");
                counter::measure(&fill, "old", 8, &mut { run_old });
                counter::measure(&fill, "new", 8, &mut { run_new });
            }
            #[cfg(not(feature = "allocations"))]
            for _ in 0..8 {
                run_old();
                run_new();
            }
        }
        let count = if cfg!(feature = "allocations") { 32 } else { 4 };
        counter::compare(label, count, run_old, run_new);
        drop(dial(addr));
    });
}

fn records<const N: usize>(label: &str, ca: &[u8], config: &Arc<ServerConfig>) {
    thread::scope(|scope| {
        let start = || {
            let (listener, addr) = listen();
            scope.spawn(move || {
                let mut s = tls(socket(listener.accept().unwrap().0), config);
                let mut buf = [0; N];
                loop {
                    s.read_exact(&mut buf).unwrap();
                    if buf[0] == 0 {
                        break;
                    }
                    s.write_all(&buf).unwrap();
                    s.flush().unwrap();
                }
            });
            dial(addr)
        };
        let reference = Reference::new(Some(ca), false);
        let candidate = Candidate::new(Some(ca), false);
        let mut a = reference.open("localhost", start()).unwrap();
        let mut b = candidate.open("localhost", start()).unwrap();
        ping::<N>(&mut a);
        ping::<N>(&mut b);
        counter::compare(label, 32, || ping::<N>(&mut a), || ping::<N>(&mut b));
        a.write_all(&[0; N]).unwrap();
        a.flush().unwrap();
        b.write_all(&[0; N]).unwrap();
        b.flush().unwrap();
    });
}

pub fn measure(name: &str, ca: &[u8], config: &Arc<ServerConfig>) {
    handshakes(&format!("{name}_full"), ca, config, false);
    handshakes(&format!("{name}_resumed"), ca, config, true);
    records::<64>(&format!("{name}_64"), ca, config);
    records::<16384>(&format!("{name}_16384"), ca, config);
}
