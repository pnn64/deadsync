//! Drive the same local peers with deterministic client time.
use super::super::*;
use rustls::{HandshakeKind, pki_types::UnixTime};
use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};

#[derive(Debug, Clone)]
pub(crate) struct Clock {
    calls: Arc<AtomicUsize>,
    start: u64,
    later: Option<u64>,
    fail: usize,
}
impl Clock {
    pub(crate) fn new(start: u64, later: Option<u64>, fail: usize) -> Self {
        Self {
            calls: Arc::default(),
            start,
            later,
            fail,
        }
    }
    fn read(&self) -> Option<u64> {
        let n = self.calls.fetch_add(1, Relaxed) + 1;
        if n == self.fail {
            None
        } else if n <= 2 {
            Some(self.start)
        } else {
            self.later
        }
    }
    pub(crate) fn count(&self) -> usize {
        self.calls.load(Relaxed)
    }
    pub(crate) fn reference(&self, ca: &'static [u8], resume: bool) -> Reference {
        let mut client = Reference::new(Some(ca), resume);
        Arc::get_mut(&mut client.0).unwrap().time_provider = Arc::new(self.clone());
        client
    }
    pub(crate) fn native(&self, ca: &[u8], resume: bool) -> Candidate {
        let clock = self.clone();
        Candidate(Arc::new(
            deadlib_net::ConnectorBuilder::default()
                .add_root_certificate(ca)
                .unwrap()
                .resumption(resume)
                .time_provider(move || clock.read())
                .build(),
        ))
    }
}
impl rustls::time_provider::TimeProvider for Clock {
    fn current_time(&self) -> Option<UnixTime> {
        self.read()
            .map(|t| UnixTime::since_unix_epoch(Duration::from_secs(t)))
    }
}

fn handshake(client: &impl Client, cfg: &Arc<ServerConfig>) -> HandshakeKind {
    checks::exchange(
        |tcp| {
            let mut s = tls(tcp, cfg);
            s.read_exact(&mut [0]).unwrap();
            checks::reply(&mut s, b"r");
            s.conn.handshake_kind().unwrap()
        },
        |addr| {
            let mut s = client.open("localhost", dial(addr)).unwrap();
            checks::reply(&mut s, b"p");
            let mut reply = [0];
            s.read_exact(&mut reply).unwrap();
            assert_eq!(reply, *b"r");
        },
    )
    .0
}

pub(crate) fn check(ca: &'static [u8]) {
    let start = UnixTime::now().as_secs();
    let mut count = 0;
    for version in [&version::TLS12, &version::TLS13] {
        let peer = server(version);
        for (t, fail) in [(0, 0), (start + 604800, 0), (start, 1)] {
            let a = Clock::new(t, None, fail);
            let b = Clock::new(t, None, fail);
            let expected = checks::rejection(&a.reference(ca, true), &peer, "localhost");
            assert_eq!(
                checks::rejection(&b.native(ca, true), &peer, "localhost"),
                expected
            );
            assert_eq!((a.count(), b.count()), (1, 1));
            // Exercise the production builder.
            let shared = deadlib_net::TlsConfigBuilder::default()
                .with_root_certificates([ca])
                .unwrap()
                .time_provider(move || (fail == 0).then_some(t))
                .build();
            let shared = Candidate(Arc::new(shared));
            assert_eq!(checks::rejection(&shared, &peer, "localhost"), expected);
            count += 2;
        }
    }
    let keys = rustls::crypto::aws_lc_rs::Ticketer::new().unwrap();
    let peer = renewal::peer(&server(&version::TLS12), &keys, 60, false);
    for (elapsed, fail, resume) in [
        (60, 0, true),
        (61, 0, true),
        (0, 2, true),
        (0, 3, true),
        (0, 0, false),
        (0, 2, false),
    ] {
        let a = Clock::new(start, Some(start + elapsed), fail);
        let b = Clock::new(start, Some(start + elapsed), fail);
        let old = a.reference(ca, resume);
        let new = b.native(ca, resume);
        for n in 0..2 {
            // With resumption disabled this peer issues no session.
            // The second clock call belongs to the next certificate.
            if n == 1 && !resume && fail == 2 {
                let expected = checks::rejection(&old, &peer, "localhost");
                assert_eq!(expected.1, "failed to get current time");
                assert_eq!(checks::rejection(&new, &peer, "localhost"), expected);
                assert_eq!((a.count(), b.count()), (2, 2));
                count += 1;
                continue;
            }
            let kind = handshake(&old, &peer);
            assert_eq!(handshake(&new, &peer), kind);
            assert_eq!(
                a.count(),
                b.count(),
                "elapsed={elapsed} fail={fail} resume={resume} step={n}"
            );
            assert_eq!(
                kind,
                if n == 1 && resume && fail == 0 && elapsed <= 60 {
                    HandshakeKind::Resumed
                } else {
                    HandshakeKind::Full
                }
            );
            count += 1;
        }
    }
    eprintln!("{count} certificate and TLS 1.2 clock comparisons passed");
}
