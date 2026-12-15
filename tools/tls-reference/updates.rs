//! Exercise the public client over a real local TLS 1.3 connection.
//! Count writes at the transport, including any made during read or flush.
use super::*;
use std::cell::Cell;
use std::io;

struct Count<'a>(TcpStream, &'a Cell<usize>);
impl Read for Count<'_> {
    fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
        self.0.read(out)
    }
}
impl Write for Count<'_> {
    fn write(&mut self, data: &[u8]) -> io::Result<usize> {
        let n = self.0.write(data)?;
        self.1.set(self.1.get() + n);
        Ok(n)
    }
    fn flush(&mut self) -> io::Result<()> {
        self.0.flush()
    }
}

fn round_trip(
    client: &impl Client,
    peer: &Arc<ServerConfig>,
    requests: &[u8],
) -> Vec<(usize, usize)> {
    checks::exchange(
        |tcp| {
            let mut s = tls(tcp, peer);
            let mut byte = [0];
            s.read_exact(&mut byte).unwrap();
            assert_eq!(byte, *b"p");
            for &n in requests {
                for _ in 0..n {
                    s.conn.refresh_traffic_keys().unwrap();
                }
                checks::reply(&mut s, &[n]);
                if n <= 32 {
                    // The peer must decrypt the application byte under the new key.
                    s.read_exact(&mut byte).unwrap();
                    assert_eq!(byte, [n]);
                }
            }
        },
        |addr| {
            let sent = Cell::new(0);
            let mut s = client.open("localhost", Count(dial(addr), &sent)).unwrap();
            checks::reply(&mut s, b"p");
            let mut results = Vec::new();
            for &n in requests {
                sent.set(0);
                let mut byte = [0];
                let result = s.read_exact(&mut byte);
                if n > 32 {
                    let err = result.unwrap_err();
                    assert_eq!(err.kind(), io::ErrorKind::InvalidData);
                    assert_eq!(err.to_string(), "peer misbehaved: TooManyKeyUpdateRequests");
                    results.push((sent.get(), 0));
                    break;
                }
                result.unwrap();
                assert_eq!(byte, [n]);
                s.flush().unwrap();
                let before = sent.get();
                checks::reply(&mut s, &[n]);
                results.push((before, sent.get()));
            }
            results
        },
    )
    .1
}

pub(super) fn check(ca: &'static [u8], peer: &Arc<ServerConfig>) {
    let old = Reference::new(Some(ca), false);
    let new = Candidate::new(Some(ca), false);
    for requests in [&[1, 2, 32, 32, 1, 0][..], &[33]] {
        let expected = round_trip(&old, peer, requests);
        assert_eq!(round_trip(&new, peer, requests), expected);
    }
    eprintln!("TLS 1.3 key updates passed");
}
