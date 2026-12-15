//! Verify Finished failures independently of record authentication failures.
use super::*;
use flight::Cipher;
use rustls::HandshakeKind;

fn sequence<C: Client>(
    ca: &'static [u8],
    cfg: &Arc<ServerConfig>,
    limit: usize,
    resume: bool,
    body: &[u8],
) -> (
    auth::Observation,
    Option<HandshakeKind>,
    Option<HandshakeKind>,
) {
    let client = C::new(Some(ca), true);
    let attempt = || auth::observe_kind(&client, cfg, limit, "localhost");
    if resume {
        let (first, kind) = attempt();
        assert!(first.succeeded(), "{first:?}");
        assert_eq!(kind, Some(HandshakeKind::Full));
    }
    let (failed, kind) = flight::with_body(20, body, attempt);
    assert!(!failed.succeeded(), "{failed:?}");
    let (retry, next) = attempt();
    assert!(retry.succeeded(), "{retry:?}");
    (failed, kind, next)
}

pub(super) fn check(ca: &'static [u8]) {
    let mut count = 0;
    for tls12 in [true, false] {
        for cipher in [Cipher::Aes128, Cipher::Aes256, Cipher::ChaCha] {
            let mut cfg = flight::protected_peer(tls12, cipher);
            Arc::make_mut(&mut cfg).send_tls13_tickets = 1;
            let n = if tls12 {
                12
            } else if matches!(cipher, Cipher::Aes256) {
                48
            } else {
                32
            };
            for resume in [false, true] {
                for limit in [16384, 7] {
                    for size in [n, 0, n - 1, n + 1] {
                        let body = &[0; 49][..size];
                        let a = sequence::<Reference>(ca, &cfg, limit, resume, body);
                        let b = sequence::<Candidate>(ca, &cfg, limit, resume, body);
                        use HandshakeKind::{Full, Resumed};
                        assert_eq!(a.1, Some(if resume { Resumed } else { Full }));
                        // TLS 1.2 keeps a previously authenticated session. The
                        // single TLS 1.3 ticket has already been consumed.
                        assert_eq!(a.2, Some(if tls12 && resume { Resumed } else { Full }));
                        assert_eq!(
                            a, b,
                            "tls12={tls12} {cipher:?} resume={resume} limit={limit} len={size}"
                        );
                        count += 1;
                    }
                }
            }
        }
    }
    assert_eq!(count, 96);
    eprintln!("{count} Finished checks passed");
}
