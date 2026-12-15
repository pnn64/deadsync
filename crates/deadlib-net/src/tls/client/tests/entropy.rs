use super::*;
use std::cell::Cell;

thread_local! {
    static FAIL_AT: Cell<Option<usize>> = const { Cell::new(None) };
}

// Faults only ever suppress a draw. Successful draws always use the OS.
pub(in super::super) fn fail_draw() -> bool {
    match FAIL_AT.get() {
        None => false,
        Some(0) => true,
        Some(n) => {
            FAIL_AT.set(Some(n - 1));
            false
        }
    }
}

struct Reset;
impl Drop for Reset {
    fn drop(&mut self) {
        FAIL_AT.set(None);
    }
}

struct Unused;
impl Read for Unused {
    fn read(&mut self, _: &mut [u8]) -> Result<usize> {
        panic!("read before the first I/O")
    }
}
impl Write for Unused {
    fn write(&mut self, _: &[u8]) -> Result<usize> {
        panic!("write before the first I/O")
    }
    fn flush(&mut self) -> Result<()> {
        panic!("flush before the first I/O")
    }
}

#[test]
fn tls12_only_defers_key_exchange_until_the_server_reply() {
    let _reset = Reset;
    let config = Arc::new(
        Connector::builder()
            .cipher_suites(&[0xc02b])
            .unwrap()
            .build(),
    );
    FAIL_AT.set(Some(1));
    let mut s = config
        .open("localhost", io::Cursor::new(Vec::new()))
        .unwrap();
    assert_eq!(s.flush().unwrap_err().kind(), io::ErrorKind::UnexpectedEof);
    assert_eq!(FAIL_AT.get(), Some(0));
    assert_eq!(s.transport().get_ref()[43], 0);
}

#[test]
fn initial_entropy_failures_precede_transport_io() {
    let _reset = Reset;
    for (hint, draws) in [
        (None, 4),
        (Some(hello::HYBRID), 3),
        (Some(hello::P384), 2),
        (Some(hello::P256), 2),
        (Some(hello::X25519), 2),
    ] {
        let connector = Arc::new(Connector::default());
        let client = connector.client("localhost");
        client
            .cache
            .as_ref()
            .unwrap()
            .save(client.host, |state| state.hint = hint);
        for draw in 0..draws {
            FAIL_AT.set(Some(draw));
            let err = connector
                .open(client.host, Unused)
                .err()
                .expect("open accepted a failed entropy draw");
            assert_eq!(err.kind(), io::ErrorKind::Other);
            assert_eq!(err.to_string(), "failed to get random bytes");
        }
        FAIL_AT.set(None);
        let mut stream = connector
            .open(client.host, io::Cursor::new(Vec::new()))
            .unwrap();
        FAIL_AT.set(Some(0));
        assert_eq!(
            stream.flush().unwrap_err().kind(),
            io::ErrorKind::UnexpectedEof
        );
        assert_eq!(stream.transport().get_ref().first(), Some(&22));
    }
}

#[test]
fn invalid_name_precedes_entropy_and_failed_open_consumes_the_offer() {
    let _reset = Reset;
    let connector = Arc::new(Connector::default());
    let client = connector.client("localhost");
    let cache = client.cache.as_ref().unwrap();
    cache.save(client.host, |state| {
        state.hint = Some(hello::X25519);
        super::cache_ticket(state, b"one-shot", 60, now().unwrap());
    });
    FAIL_AT.set(Some(0));
    let err = connector.open("bad name", Unused).err().unwrap();
    assert_eq!(err.to_string(), "invalid dns name");
    assert_eq!(
        connector
            .open(client.host, Unused)
            .err()
            .unwrap()
            .to_string(),
        "failed to get random bytes"
    );
    cache.lookup(client.host, |state| {
        assert!(state.tickets.is_empty());
        assert_eq!(state.hint, Some(hello::X25519));
    });
}
