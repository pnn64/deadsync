//! ECDHE client, RFC 5246, 5077, 7627 and 8422. The transcript includes
//! tickets and both Finished messages in the order sent on this connection.
use super::super::{
    kdf::{Hmac, wipe},
    record::{Error as RecordError, Version::Tls12},
    schedule::matches_tag,
};
use super::*;
use parse::Expected;
use std::sync::Arc;
use stream::{Channel, Negotiated, Traffic};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) struct Id {
    bytes: [u8; 32],
    len: usize,
}
impl Id {
    pub(super) fn new(id: &[u8]) -> Self {
        let mut bytes = [0; 32];
        bytes[..id.len()].copy_from_slice(id);
        Self {
            bytes,
            len: id.len(),
        }
    }
}
#[derive(Clone)]
struct Master([u8; 48]);
impl Drop for Master {
    fn drop(&mut self) {
        wipe(&mut self.0);
    }
}

// Scoped to the same immutable name, roots and ALPN policy as TLS 1.3.
// TLS 1.2 sessions can be offered more than once.
#[derive(Clone)]
pub(super) struct Session {
    master: Master,
    suite: u16,
    group: u16,
    ems: bool,
    id: Id,
    ticket: Option<Arc<[u8]>>,
    expires: Option<u64>,
}
impl Session {
    pub(super) fn valid(&self, at: u64) -> bool {
        self.expires.is_none_or(|end| at <= end)
    }
    pub(super) fn id(&self) -> Option<&[u8]> {
        // A ticket needs a fresh, random ID for detecting acceptance.
        self.ticket
            .is_none()
            .then_some(&self.id.bytes[..self.id.len])
    }
    pub(super) fn ticket(&self) -> &[u8] {
        self.ticket.as_deref().unwrap_or_default()
    }
}

// Do not change the ticket of a concurrent handshake that already
// borrowed this session. Keep large identities only for equal-size renewals.
fn replacement(previous: Option<Arc<[u8]>>, bytes: &[u8]) -> Arc<[u8]> {
    if let Some(mut slot) = previous
        && slot.len() == bytes.len()
        && let Some(buf) = Arc::get_mut(&mut slot)
    {
        buf.copy_from_slice(bytes);
        return slot;
    }
    Arc::from(bytes)
}

fn expiration(at: u64, lifetime: u32) -> Option<u64> {
    (lifetime != 0).then(|| at.saturating_add(u64::from(lifetime.min(604800))))
}

pub(super) struct Params {
    pub suite: u16,
    pub randoms: [[u8; 32]; 2],
    pub ems: bool,
    pub status: bool,
    pub ticket: bool,
    pub id: Id,
    pub alpn: Option<hello::ProtocolId>,
    pub resumed: bool,
}

mod progress;
pub(super) use progress::{Saved, connect};

struct SignedShare<'a> {
    share: Share<'a>,
    encoded: &'a [u8],
    scheme: u16,
    signature: &'a [u8],
}

fn signed_share(data: &[u8]) -> Result<SignedShare<'_>> {
    let [3, hi, lo, len @ 1..=255, tail @ ..] = data else {
        return Err(parse::missing_exchange());
    };
    let (key, proof) = tail
        .split_at_checked(usize::from(*len))
        .ok_or_else(parse::missing_exchange)?;
    let (scheme, signature) = parse::signature(proof, true)?;
    Ok(SignedShare {
        share: Share {
            group: u16::from_be_bytes([*hi, *lo]),
            key,
        },
        encoded: &data[..4 + key.len()],
        scheme,
        signature,
    })
}

fn verify_share<'a>(
    exchange: SignedShare<'a>,
    cert: &Certificate<'_>,
    params: &Params,
) -> Result<Share<'a>> {
    let SignedShare {
        share,
        encoded,
        scheme,
        signature,
    } = exchange;
    let n = encoded.len();
    let mut signed = [0; 64 + 4 + 255];
    signed[..64].copy_from_slice(params.randoms.as_flattened());
    signed[64..64 + n].copy_from_slice(encoded);
    let signed = &signed[..64 + n];
    // TLS 1.2 authenticates the exact encoded curve parameters and public
    // point. The cipher suite restricts which signature family may sign it.
    match (params.suite, scheme) {
        (0xc02f | 0xc030 | 0xcca8, 0x0401 | 0x0501 | 0x0601 | 0x0804..=0x0806) => {
            cert.rsa(scheme, signed, signature)
        }
        (0xc02b | 0xc02c | 0xcca9, 0x0403 | 0x0503 | 0x0603) => {
            cert.ecdsa(scheme, signed, signature, false)
        }
        (0xc02b | 0xc02c | 0xcca9, 0x0807) => cert.ed25519(signed, signature),
        (0xc02f | 0xc030 | 0xcca8, 0x0201) | (0xc02b | 0xc02c | 0xcca9, 0x0203) => {
            return Err(alert::unadvertised_signature());
        }
        _ => {
            return Err(alert::reject(
                "peer misbehaved: SignedKxWithWrongAlgorithm",
                47,
            ));
        }
    }
    .map_err(|e| alert::handshake_signature(cert, scheme, e))?;
    // Only diagnose group selection after authenticating the parameters.
    if !matches!(share.group, hello::X25519 | hello::P256 | hello::P384) {
        return Err(alert::reject(
            "peer misbehaved: SelectedUnofferedKxGroup",
            47,
        ));
    }
    Ok(share)
}

fn traffic<H: Hash, C: Cipher, const N: usize>(
    prf: &Hmac<H>,
    p: &Params,
) -> Result<Traffic<H, C, N>> {
    let fixed = if C::EXPLICIT_NONCE { 4 } else { 12 };
    let mut block = [0; 88];
    let seed = [p.randoms[1], p.randoms[0]];
    prf.prf(
        b"key expansion",
        seed.as_flattened(),
        &mut block[..2 * N + fixed + 12],
    );
    let mut client = [0; 12];
    let mut server = [0; 12];
    let ivs = &block[2 * N..];
    client[..fixed].copy_from_slice(&ivs[..fixed]);
    server[..fixed].copy_from_slice(&ivs[fixed..2 * fixed]);
    if C::EXPLICIT_NONCE {
        client[4..].copy_from_slice(&ivs[8..16]);
    }
    let tx = Sender::new(Tls12, &block[..N], client, 0);
    let rx = Receiver::new(Tls12, &block[N..2 * N], server, 0);
    wipe(&mut block);
    Ok(Traffic {
        tx: tx.ok_or_else(|| invalid("unsupported cipher"))?,
        rx: rx.ok_or_else(|| invalid("unsupported cipher"))?,
        app: None,
    })
}

fn seal_finished<H: Hash, C: Cipher>(
    tx: &mut Sender<C>,
    prf: &Hmac<H>,
    t: &mut Transcript<H>,
    packet: &mut [u8],
    n: usize,
) -> Result<usize> {
    let mut verify = [0; 16];
    verify[..4].copy_from_slice(&[20, 0, 0, 12]);
    prf.prf(b"client finished", t.hash().as_ref(), &mut verify[4..]);
    t.push(&verify);
    packet[n..n + 6].copy_from_slice(wire::CCS);
    let len = tx
        .seal(22, &verify, &mut packet[n + 6..])
        .map_err(|_| invalid("TLS 1.2 Finished encryption"))?
        .len();
    Ok(n + 6 + len)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn session() -> Session {
        Session {
            master: Master([0; 48]),
            suite: 0xc02f,
            group: hello::P256,
            ems: true,
            id: Id::new(&[1, 2]),
            ticket: None,
            expires: Some(100),
        }
    }

    #[test]
    fn ticket12_accepts_empty_and_borrows_the_exact_identity() {
        assert_eq!(parse::ticket12(&[0; 6]).unwrap(), (&[][..], 0));
        let body = [1, 2, 3, 4, 0, 2, 9, 8];
        let (id, lifetime) = parse::ticket12(&body).unwrap();
        assert_eq!(lifetime, 0x01020304);
        assert!(std::ptr::eq(id, &body[6..]));
        for n in 0..body.len() {
            let err = parse::ticket12(&body[..n]).unwrap_err();
            assert_eq!(alert::reply(&err), Some(50));
            let reason = match n {
                0..=3 => r#"MissingData("u32")"#,
                4..=5 => r#"MissingData("u16")"#,
                _ => "MessageTooShort",
            };
            assert!(err.to_string().ends_with(reason));
        }
        let err = parse::ticket12(&[0; 7]).unwrap_err();
        assert_eq!(alert::reply(&err), Some(50));
        assert!(
            err.to_string()
                .ends_with(r#"TrailingData("HandshakeMessagePayload")"#)
        );
    }

    #[test]
    fn ticket_lifetime_starts_at_authentication_and_is_bounded() {
        assert_eq!(expiration(42, 0), None);
        assert_eq!(expiration(42, 1), Some(43));
        for lifetime in [604800, 604801, u32::MAX] {
            assert_eq!(expiration(42, lifetime), Some(604842));
        }
        assert_eq!(expiration(u64::MAX - 1, 10), Some(u64::MAX));
    }

    #[test]
    fn renewals_reuse_only_an_exclusive_equal_size_ticket() {
        let first = replacement(None, b"old");
        let ptr = first.as_ptr();
        let same = replacement(Some(first), b"new");
        assert_eq!(ptr, same.as_ptr());
        assert_eq!(&*same, b"new");
        let in_flight = same.clone();
        let next = replacement(Some(same), b"abc");
        assert_eq!(&*in_flight, b"new");
        assert_eq!(&*next, b"abc");
        assert!(!Arc::ptr_eq(&in_flight, &next));
        let short = replacement(Some(next), b"x");
        assert_eq!(&*short, b"x");
        assert_eq!(&*replacement(Some(short), &[3; 256]), &[3; 256]);
    }

    #[test]
    fn session_id_ticket_and_expiration() {
        let mut s = session();
        assert_eq!(s.id(), Some(&[1, 2][..]));
        assert!(s.ticket().is_empty());
        assert!(s.valid(100));
        assert!(!s.valid(101));
        s.expires = None;
        s.ticket = Some(Arc::from(&[3, 4][..]));
        assert!(s.valid(u64::MAX));
        assert_eq!(s.id(), None);
        assert_eq!(s.ticket(), [3, 4]);
    }

    #[test]
    fn paused_finished_preserves_a_concurrent_ticket_replacement() {
        struct Socket {
            input: io::Cursor<Vec<u8>>,
            output: Vec<u8>,
            limit: usize,
        }
        impl Read for Socket {
            fn read(&mut self, out: &mut [u8]) -> Result<usize> {
                self.input.read(out)
            }
        }
        impl Write for Socket {
            fn write(&mut self, data: &[u8]) -> Result<usize> {
                let n = data.len().min(self.limit - self.output.len());
                if n == 0 {
                    return Err(io::ErrorKind::TimedOut.into());
                }
                self.output.extend_from_slice(&data[..n]);
                Ok(n)
            }
            fn flush(&mut self) -> Result<()> {
                Ok(())
            }
        }

        let client = Client::new("localhost", &[], &[], true);
        let mut prepared = client.prepare().unwrap();
        let old = session();
        let params = Params {
            suite: old.suite,
            randoms: [[0; 32]; 2],
            ems: old.ems,
            status: false,
            ticket: true,
            id: old.id,
            alpn: None,
            resumed: true,
        };
        // Abbreviated AES-128 handshake with empty hello transcripts.
        let ticket = [4, 0, 0, 7, 0, 0, 0, 60, 0, 1, 9];
        let mut transcript = Transcript::<Sha256>::default();
        transcript.push(&ticket);
        let prf = Hmac::<Sha256>::new(&old.master.0);
        let mut finished = [0; 16];
        finished[..4].copy_from_slice(&[20, 0, 0, 12]);
        prf.prf(
            b"server finished",
            transcript.hash().as_ref(),
            &mut finished[4..],
        );
        let mut block = [0; 40];
        prf.prf(b"key expansion", &[0; 64], &mut block);
        let mut iv = [0; 12];
        iv[..4].copy_from_slice(&block[36..]);
        let mut server = Sender::<Aes<16>>::new(Tls12, &block[16..32], iv, 0).unwrap();
        let mut record = [0; 64];
        let ciphertext = server.seal(22, &finished, &mut record).unwrap();
        let mut socket = Socket {
            input: io::Cursor::new(
                [&[22, 3, 3, 0, 11][..], &ticket, wire::CCS, ciphertext].concat(),
            ),
            output: vec![],
            limit: 12,
        };
        prepared.session = Some(old);
        let mut pending = None;
        let err = connect(
            &client,
            Wire::new(&mut socket),
            params,
            prepared,
            &mut pending,
            (vec![], vec![]),
            false,
        )
        .err()
        .unwrap();
        assert_eq!(err.kind(), io::ErrorKind::TimedOut);
        assert_eq!(socket.output.len(), 12);
        assert_eq!(client.prepare().unwrap().session.unwrap().ticket(), &[9]);
        client.cache.as_ref().unwrap().save(client.host, |state| {
            state.session.as_mut().unwrap().ticket = Some(Arc::from(&[8][..]));
        });
        let err = handshake::start(&client, &mut socket, &mut pending)
            .err()
            .unwrap();
        assert_eq!(err.kind(), io::ErrorKind::TimedOut);
        socket.limit = usize::MAX;
        handshake::start(&client, &mut socket, &mut pending).unwrap();
        assert_eq!(socket.output.len(), wire::CCS.len() + ciphertext.len());
        assert_eq!(client.prepare().unwrap().session.unwrap().ticket(), &[8]);
    }

    #[test]
    fn resumed_parameters_are_bound_to_the_session() {
        let client = Client::new("localhost", &[], &[], true);
        for (old, suite, ems) in [
            (None, 0xc02f, true),
            (Some(session()), 0xc02b, true),
            (Some(session()), 0xc02b, false),
            (Some(session()), 0xc02f, false),
        ] {
            let params = Params {
                suite,
                randoms: [[0; 32]; 2],
                ems,
                status: false,
                ticket: false,
                id: Id::new(&[1, 2]),
                alpn: None,
                resumed: true,
            };
            let mut socket = io::Cursor::new(Vec::new());
            let mut prepared = client.prepare().unwrap();
            prepared.session = old;
            let err = connect(
                &client,
                Wire::new(&mut socket),
                params,
                prepared,
                &mut None,
                (vec![], vec![]),
                false,
            )
            .err()
            .unwrap();
            assert_eq!(err.kind(), io::ErrorKind::InvalidData);
            assert!(socket.into_inner().is_empty());
            let expected = match (suite, ems) {
                (0xc02b, _) => "peer misbehaved: ResumptionOfferedWithVariedCipherSuite",
                (_, false) => "peer misbehaved: ResumptionOfferedWithVariedEms",
                _ => "unexpected resumption",
            };
            assert_eq!(err.to_string(), expected);
        }
    }

    #[test]
    fn exchange_requires_complete_parameters_and_signature() {
        let wire = [3, 0, 29, 3, 1, 2, 3, 8, 4, 0, 2, 9, 10];
        let share = signed_share(&wire).unwrap();
        assert_eq!(share.share.group, hello::X25519);
        assert!(std::ptr::eq(share.share.key, &wire[4..7]));
        assert!(std::ptr::eq(share.encoded, &wire[..7]));
        assert_eq!(share.scheme, 0x0804);
        assert!(std::ptr::eq(share.signature, &wire[11..]));
        let check = |bytes: &[u8]| {
            let err = signed_share(bytes).err().unwrap();
            assert_eq!(
                err.to_string(),
                "received corrupt message of type MissingKeyExchange"
            );
            assert_eq!(alert::reply(&err), Some(50));
        };
        for end in 0..wire.len() {
            check(&wire[..end]);
        }
        check(&[3, 0, 29, 0, 8, 4, 0, 0]);
        check(&[1, 0, 29, 1, 1, 8, 4, 0, 0]);
        check(&[wire.as_slice(), &[1]].concat());
        // A complete, unknown group still has to pass authentication.
        let mut largest = vec![3, 0xff, 0xff, 255];
        largest.extend_from_slice(&[1; 255]);
        largest.extend_from_slice(&[8, 4, 0, 0]);
        let share = signed_share(&largest).unwrap();
        assert_eq!(share.share.group, u16::MAX);
        assert_eq!(share.share.key.len(), 255);
        assert_eq!(share.encoded.len(), 259);
    }

    #[test]
    fn server_done_can_follow_a_request_or_span_records() {
        let done = [14, 0, 0, 0];
        for split in 0..=done.len() {
            let mut input = Vec::new();
            for chunk in [&done[..split], &done[split..]] {
                if !chunk.is_empty() {
                    input.extend([22, 3, 3, 0, chunk.len() as u8]);
                    input.extend_from_slice(chunk);
                }
            }
            let mut wire = Wire::new(input.as_slice());
            let mut scratch = Vec::new();
            assert!(
                !wire
                    .consume_handshake(Some(13), None, &mut scratch, |_| panic!())
                    .unwrap()
            );
            assert!(
                wire.consume_handshake(Some(14), None, &mut scratch, |msg| {
                    assert_eq!(msg, done);
                    Ok(())
                })
                .unwrap()
            );
            wire.aligned().unwrap();
            if split == 0 || split == done.len() {
                assert_eq!(scratch.capacity(), 0);
            }
        }
    }

    #[test]
    fn certificate_request_lengths() {
        let req = [1, 1, 0, 2, 4, 3, 0, 4, 0, 2, 8, 7];
        parse::request12(&req).unwrap();
        parse::request12(&[1, 1, 0, 2, 4, 3, 0, 0]).unwrap();
        for n in 0..req.len() {
            assert!(parse::request12(&req[..n]).is_err());
        }
        for bad in [
            &[1, 1, 0, 0, 0, 0][..],
            &[1, 1, 0, 1, 4, 0, 0],
            &[1, 1, 0, 2, 4, 3, 0, 0, 0],
            &[1, 1, 0, 2, 4, 3, 0, 2, 0, 3],
        ] {
            assert!(parse::request12(bad).is_err());
        }
    }

    #[test]
    fn change_cipher_decodes_the_next_handshake_before_rejecting_it() {
        let done = [14, 0, 0, 0];
        let mut scratch = Vec::with_capacity(16);
        let capacity = scratch.capacity();
        for n in 0..=done.len() {
            let mut input = vec![22, 3, 3, 0, (4 + n) as u8, 4, 0, 0, 0];
            input.extend(&done[..n]);
            if n < done.len() {
                input.extend([22, 3, 3, 0, (done.len() - n) as u8]);
                input.extend(&done[n..]);
            }
            let mut wire = Wire::new(&input[..]);
            wire.message(None, &mut scratch, false).unwrap();
            let err = wire.change_cipher(&mut scratch).unwrap_err();
            assert_eq!(
                err.to_string(),
                "received unexpected message: got Handshake when expecting ChangeCipherSpec"
            );
            assert_eq!(alert::reply(&err), Some(10));
            assert_eq!(scratch.capacity(), capacity);
        }
        let mut wire = Wire::new(&[22, 3, 3, 0, 1, 14, 20, 3, 3, 0, 1, 1][..]);
        let err = wire.change_cipher(&mut scratch).unwrap_err();
        assert_eq!(
            err.to_string(),
            "peer misbehaved: MessageInterleavedWithHandshakeMessage"
        );
        assert_eq!(alert::reply(&err), None);
    }

    #[test]
    fn change_cipher_checks_the_first_byte_before_trailing_data() {
        for (first, reason) in [
            (0, "InvalidCcs"),
            (1, r#"TrailingData("ChangeCipherSpecPayload")"#),
            (2, "InvalidCcs"),
        ] {
            let record = [20, 3, 3, 0, 2, first, 1];
            let err = Wire::new(&record[..])
                .change_cipher(&mut Vec::new())
                .unwrap_err();
            assert_eq!(alert::reply(&err), Some(50));
            assert!(err.to_string().ends_with(reason));
        }
    }

    #[test]
    fn change_cipher_is_mandatory() {
        for bad in [
            &wire::CCS[..5],
            &[20, 3, 3, 0, 1, 2],
            &[20, 3, 3, 0, 2, 1, 1],
            &[22, 3, 3, 0, 1, 1],
        ] {
            assert!(Wire::new(bad).change_cipher(&mut vec![]).is_err());
        }
        let mut wire = Wire::new(wire::CCS);
        wire.change_cipher(&mut vec![]).unwrap();
        wire.aligned().unwrap();
    }

    #[test]
    fn maximum_record_includes_explicit_nonce() {
        fn check<C: Cipher>(key: &[u8]) {
            let Some(mut tx) = Sender::<C>::new(Tls12, key, [0; 12], 1) else {
                return;
            };
            let mut rx = Receiver::<C>::new(Tls12, key, [0; 12], 1).unwrap();
            let data = [0x57; wire::MAX];
            let mut out = [0; wire::MAX + 29];
            let packet = tx.seal(23, &data, &mut out).unwrap();
            let mut io = Wire::new(&packet[..]);
            assert_eq!(
                io.record(Some(&mut rx), wire::Phase::Application).unwrap(),
                23
            );
            assert_eq!(&io.buf[io.pending], data);
        }
        check::<Aes<16>>(&[1; 16]);
        check::<Aes<32>>(&[1; 32]);
        check::<ChaCha>(&[1; 32]);
    }
}
