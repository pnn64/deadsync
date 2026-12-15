//! Exercise the public native client policy against a Rustls client and peer.
//! Keep the debug capture out of all timed operations.
pub(super) mod clock;
pub(super) mod roots;
use super::{
    checks::{exchange, rejection, reply},
    *,
};
use deadlib_log::{Level, LevelFilter, Log, Record};
use deadlib_net::Connector;
use rustls::{ClientConfig, HandshakeKind, RootCertStore, client::Resumption};
use std::sync::{Mutex, Once};

struct Capture(Mutex<Vec<String>>);
static EVENTS: Capture = Capture(Mutex::new(Vec::new()));
static INIT: Once = Once::new();

impl Log for Capture {
    fn enabled(&self, level: Level, target: &str) -> bool {
        (level == Level::Debug && target == "rustls::client::hs")
            || (cfg!(test) && level == Level::Warn && target == "rustls::common_state")
    }
    fn log(&self, record: Record<'_>) {
        if self.enabled(record.level, record.target) {
            self.0.lock().unwrap().push(record.args.to_string());
        }
    }
    fn flush(&self) {}
}

fn connect(
    client: &impl Client,
    peer: &Arc<ServerConfig>,
    sni: bool,
    resumed: bool,
    protocol: &[u8],
) -> Vec<String> {
    EVENTS.0.lock().unwrap().clear();
    let ((), ()) = exchange(
        |tcp| {
            let mut s = tls(tcp, peer);
            let mut bytes = [0; 5];
            s.read_exact(&mut bytes).unwrap();
            assert_eq!(s.conn.server_name(), sni.then_some("localhost"));
            assert_eq!(s.conn.alpn_protocol(), Some(protocol));
            let kind = if resumed {
                HandshakeKind::Resumed
            } else {
                HandshakeKind::Full
            };
            assert_eq!(s.conn.handshake_kind(), Some(kind));
            reply(&mut s, &bytes);
        },
        |addr| {
            let mut stream = client.open("localhost", dial(addr)).unwrap();
            reply(&mut stream, b"proof");
            let mut bytes = [0; 5];
            stream.read_exact(&mut bytes).unwrap();
            assert_eq!(&bytes, b"proof");
        },
    );
    std::mem::take(&mut *EVENTS.0.lock().unwrap())
}

#[cfg(test)]
pub(super) fn warnings(run: impl FnOnce()) -> Vec<String> {
    INIT.call_once(|| deadlib_log::set_logger(&EVENTS).unwrap());
    EVENTS.0.lock().unwrap().clear();
    deadlib_log::set_max_level(LevelFilter::Warn);
    run();
    deadlib_log::set_max_level(LevelFilter::Off);
    std::mem::take(&mut *EVENTS.0.lock().unwrap())
}

pub(super) fn check(ca: &[u8], peer: &Arc<ServerConfig>) {
    INIT.call_once(|| deadlib_log::set_logger(&EVENTS).unwrap());
    deadlib_log::set_max_level(LevelFilter::Debug);
    for (sni, resume) in [(true, true), (false, false)] {
        let protocol: &[u8] = if sni { b"http/1.1" } else { b"demo\0'\xff" };
        let mut server = (**peer).clone();
        server.alpn_protocols = vec![protocol.to_vec(), b"second".to_vec()];
        let server = Arc::new(server);
        let reference = reference(ca, sni, resume, protocol);
        // Drop the input DER before connecting. The connector owns its anchors.
        let bytes = ca.to_vec();
        let dynamic_protocol = protocol.to_vec();
        let native = native(&bytes, sni, resume, &dynamic_protocol);
        drop(dynamic_protocol);
        drop(bytes);
        for resumed in [false, resume] {
            let expected = connect(&reference, &server, sni, resumed, protocol);
            assert!(!expected.is_empty());
            assert_eq!(connect(&native, &server, sni, resumed, protocol), expected);
        }
        assert_eq!(
            rejection(&native, &server, "wrong.invalid"),
            rejection(&reference, &server, "wrong.invalid")
        );
        let empty = Candidate(Arc::new(
            Connector::builder()
                .with_root_certificates(std::iter::empty::<&[u8]>())
                .unwrap()
                .build(),
        ));
        assert!(
            rejection(&empty, peer, "localhost")
                .1
                .contains("UnknownIssuer")
        );
    }
    deadlib_log::set_max_level(LevelFilter::Off);
    eprintln!("custom trust, SNI, ALPN, resumption and client handshake debug events passed");
}

pub(super) fn reference(ca: &[u8], sni: bool, resume: bool, protocol: &[u8]) -> Reference {
    let mut store = RootCertStore::empty();
    store.add(ca.into()).unwrap();
    let mut config = ClientConfig::builder_with_provider(Arc::new(
        rustls::crypto::aws_lc_rs::default_provider(),
    ))
    .with_safe_default_protocol_versions()
    .unwrap()
    .with_root_certificates(store)
    .with_no_client_auth();
    config.alpn_protocols = vec![b"second".to_vec(), protocol.to_vec()];
    config.enable_sni = sni;
    if !resume {
        config.resumption = Resumption::disabled();
    }
    Reference(Arc::new(config))
}

// Keep the direct Rustls construction above as an independent control.
pub(super) fn configured(ca: &[u8], sni: bool, resume: bool, protocol: &[u8]) -> Reference {
    Reference(Arc::new(
        reference_net::TlsConfigBuilder::default()
            .with_root_certificates([ca])
            .unwrap()
            .alpn_protocols(&[b"second", protocol])
            .unwrap()
            .resumption(resume)
            .enable_sni(sni)
            .build(),
    ))
}

pub(super) fn native(ca: &[u8], sni: bool, resume: bool, protocol: &[u8]) -> Candidate {
    Candidate(Arc::new(
        deadlib_net::ConnectorBuilder::default()
            .with_root_certificates([ca])
            .unwrap()
            .alpn_protocols(&[b"second", protocol])
            .unwrap()
            .resumption(resume)
            .enable_sni(sni)
            .build(),
    ))
}
