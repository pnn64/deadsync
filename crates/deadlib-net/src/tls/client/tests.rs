use super::*;
use std::io::ErrorKind;

pub(super) mod entropy;

#[test]
fn rejected_handshake_retries_only_the_unsent_alert_suffix() {
    #[derive(Default)]
    struct Peer {
        reads: usize,
        hellos: usize,
        alert: Vec<u8>,
    }
    impl Read for Peer {
        fn read(&mut self, out: &mut [u8]) -> Result<usize> {
            self.reads += 1;
            match self.reads {
                1 => {
                    out[0] = 22;
                    Ok(1)
                }
                2 => Err(ErrorKind::WouldBlock.into()),
                3 => {
                    out[..2].copy_from_slice(&[2, 3]);
                    Ok(2)
                }
                4 => Err(ErrorKind::ConnectionReset.into()),
                _ => Err(ErrorKind::WouldBlock.into()),
            }
        }
    }
    impl Write for Peer {
        fn write(&mut self, buf: &[u8]) -> Result<usize> {
            if buf[0] == 22 {
                self.hellos += 1;
                return Ok(buf.len());
            }
            self.alert.push(buf[0]);
            Ok(1)
        }
        fn flush(&mut self) -> Result<()> {
            Ok(())
        }
    }
    let mut s = Arc::new(Connector::default())
        .open("localhost", Peer::default())
        .unwrap();
    // The second poll in write discovers the bad version after accepting
    // plaintext. The plaintext must never reach the peer.
    assert_eq!(s.write(b"queued").unwrap(), 6);
    assert_eq!(s.transport().alert, [21]);
    assert_eq!(s.flush().unwrap_err().kind(), ErrorKind::ConnectionReset);
    let expected = "received corrupt message of type UnknownProtocolVersion";
    assert_eq!(s.read(&mut [0]).unwrap_err().to_string(), expected);
    assert_eq!(s.write(b"later").unwrap_err().to_string(), expected);
    assert_eq!(s.flush().unwrap_err().to_string(), expected);
    assert_eq!(s.transport().alert, [21, 3, 3, 0, 2, 2, 50]);
    assert_eq!(s.transport().hellos, 1);
}

#[test]
fn transport_invalid_data_and_eof_preserve_the_incomplete_handshake() {
    #[derive(Default)]
    struct Peer(usize, usize);
    impl Read for Peer {
        fn read(&mut self, out: &mut [u8]) -> Result<usize> {
            self.0 += 1;
            let part: &[u8] = match self.0 {
                1 => &[21, 3, 3],
                2 => return Err(io::Error::new(ErrorKind::InvalidData, "transport")),
                3 => return Ok(0),
                4 => &[0, 2, 2, 40],
                _ => return Err(ErrorKind::WouldBlock.into()),
            };
            out[..part.len()].copy_from_slice(part);
            Ok(part.len())
        }
    }
    impl Write for Peer {
        fn write(&mut self, buf: &[u8]) -> Result<usize> {
            assert_eq!(buf[0], 22);
            self.1 += 1;
            Ok(buf.len())
        }
        fn flush(&mut self) -> Result<()> {
            Ok(())
        }
    }
    let mut s = Arc::new(Connector::default())
        .open("localhost", Peer::default())
        .unwrap();
    assert_eq!(s.flush().unwrap_err().to_string(), "transport");
    assert_eq!(s.flush().unwrap_err().kind(), ErrorKind::UnexpectedEof);
    for _ in 0..2 {
        assert_eq!(
            s.flush().unwrap_err().to_string(),
            "received fatal alert: HandshakeFailure"
        );
    }
    assert_eq!(s.transport().1, 1);
}

#[test]
fn handshake_headers_can_span_records_and_messages_can_share_one() {
    let input = [
        22, 3, 3, 0, 1, 2, 22, 3, 3, 0, 3, 0, 0, 2, 22, 3, 3, 0, 5, 7, 9, 8, 0, 0, 22, 3, 3, 0, 1,
        0,
    ];
    let mut wire = Wire::new(&input[..]);
    let mut msg = vec![];
    wire.message(None, &mut msg, true).unwrap();
    assert_eq!(msg, [2, 0, 0, 2, 7, 9]);
    assert!(wire.aligned().is_err());
    wire.message(None, &mut msg, true).unwrap();
    assert_eq!(msg, [8, 0, 0, 0]);
    wire.aligned().unwrap();
    assert_eq!(
        wire.message(None, &mut msg, true).unwrap_err().kind(),
        ErrorKind::UnexpectedEof
    );
}

#[test]
fn reject_bad_records_before_allocating_the_declared_message() {
    for data in [
        &[22, 3, 3, 0, 4, 11, 1, 0, 0][..],
        &[22, 3, 3, 0, 0],
        &[23, 3, 3, 0, 4, 2, 0, 0, 0],
        &[22, 3, 3, 255, 255],
        &[22, 2, 3, 0, 4, 2, 0, 0, 0],
        &[20, 3, 3, 0, 1, 0],
        &[21, 3, 3, 0, 2, 2, 40],
    ] {
        let mut msg = vec![];
        let error = Wire::new(data).message(None, &mut msg, true).unwrap_err();
        assert_eq!(error.kind(), ErrorKind::InvalidData);
        assert!(msg.capacity() < 32);
    }
    let mut truncated = Wire::new(&[22, 3, 3, 0, 5, 1, 0, 0, 1][..]);
    assert_eq!(
        truncated
            .message(None, &mut vec![], true)
            .unwrap_err()
            .kind(),
        ErrorKind::UnexpectedEof
    );
}

#[test]
fn compatibility_ccs_is_bounded_and_only_for_handshake() {
    for n in 0..=3 {
        let mut input = wire::CCS.repeat(n);
        input.extend([22, 3, 3, 0, 4, 8, 0, 0, 0]);
        for handshake in [false, true] {
            let mut wire = Wire::new(&input[..]);
            wire.select_tls13();
            assert_eq!(
                wire.message(None, &mut vec![], handshake).is_ok(),
                n == 0 || (handshake && n <= 2)
            );
        }
    }
}

#[test]
fn ticket_bounds_and_extension_lengths() {
    let mut data = vec![
        255, 255, 255, 255, 0, 0, 0, 3, 1, 4, 0, 2, 5, 6, 0, 8, 0, 42, 0, 4, 0, 0, 0, 0,
    ];
    let ticket = parse::ticket(&data).unwrap();
    assert_eq!(ticket.lifetime, 604800);
    assert_eq!(ticket.add, 3);
    assert_eq!(ticket.nonce, [4]);
    assert_eq!(ticket.id, [5, 6]);
    for n in 0..data.len() {
        assert!(parse::ticket(&data[..n]).is_err());
    }
    data[15] = 16;
    data.extend_from_within(16..);
    assert!(parse::ticket(&data).is_err());
    data[17] = 41;
    assert!(parse::ticket(&data).is_ok());
    data.push(0);
    assert!(parse::ticket(&data).is_err());
    assert!(parse::ticket(&[0; 13]).is_err());
}

#[test]
fn handshake_signature_length_errors_depend_on_the_message() {
    for (body, detail) in [
        (&[][..], r#"MissingData("SignatureScheme")"#),
        (&[8], r#"MissingData("SignatureScheme")"#),
        (&[8, 4], r#"MissingData("u16")"#),
        (&[8, 4, 0], r#"MissingData("u16")"#),
        (&[8, 4, 0, 2, 1], "MessageTooShort"),
        (
            &[8, 4, 0, 0, 1],
            r#"TrailingData("HandshakeMessagePayload")"#,
        ),
    ] {
        for (tls12, suffix) in [(true, "MissingKeyExchange"), (false, detail)] {
            let err = parse::signature(body, tls12).unwrap_err();
            assert_eq!(err.kind(), ErrorKind::InvalidData);
            assert!(err.to_string().ends_with(suffix), "{err}");
            assert_eq!(alert::reply(&err), Some(50));
        }
    }

    // Only structural errors are decoding failures. An empty signature
    // with an accurate length must reach the signature verifier.
    for tls12 in [false, true] {
        assert_eq!(
            parse::signature(&[8, 4, 0, 0], tls12).unwrap(),
            (0x0804, &[][..])
        );
        let mut body = vec![0xff; 4 + usize::from(u16::MAX)];
        body[..2].copy_from_slice(&0x0804u16.to_be_bytes());
        let (scheme, signature) = parse::signature(&body, tls12).unwrap();
        assert_eq!(scheme, 0x0804);
        assert!(std::ptr::eq(signature, &body[4..]));
    }
}

#[test]
fn encrypted_extensions_borrow_or_reassemble_at_every_record_split() {
    let msg = b"\x08\0\0\x11\0\x0f\0\x10\0\x0b\0\x09\x08http/1.1";
    let next = [11, 0, 0, 1, 7];
    for at in 0..=msg.len() {
        let mut tx = Sender::<ChaCha>::new(Tls13, &[2; 32], [0; 12], 0).unwrap();
        let mut rx = Receiver::<ChaCha>::new(Tls13, &[2; 32], [0; 12], 0).unwrap();
        let mut data = wire::CCS.to_vec();
        if at > 0 {
            data.extend_from_slice(tx.seal(22, &msg[..at], &mut [0; 128]).unwrap());
        }
        let tail = [&msg[at..], &next].concat();
        data.extend_from_slice(tx.seal(22, &tail, &mut [0; 128]).unwrap());
        let mut wire = Wire::new(data.as_slice());
        wire.select_tls13();
        let mut scratch = Vec::new();
        assert!(
            wire.consume_handshake(None, Some(&mut rx), &mut scratch, |input| {
                assert_eq!(input, msg);
                Ok(())
            })
            .unwrap()
        );
        if at == 0 || at == msg.len() {
            assert_eq!(scratch.capacity(), 0);
        } else {
            assert_eq!(scratch, msg);
        }
        wire.message(Some(&mut rx), &mut scratch, true).unwrap();
        assert_eq!(scratch, next);
        wire.aligned().unwrap();
    }
}

#[test]
fn paused_request_keeps_the_type_filter_and_following_message() {
    let request = [13, 0, 0, 8, 0, 0, 5, 0, 13, 0, 1, 7];
    let next = [11, 0, 0, 1, 8];
    for at in 1..request.len() {
        let mut tx = Sender::<ChaCha>::new(Tls13, &[2; 32], [0; 12], 0).unwrap();
        let mut rx = Receiver::<ChaCha>::new(Tls13, &[2; 32], [0; 12], 0).unwrap();
        let mut wire = Wire::new(Pausing::default());
        wire.select_tls13();
        wire.io.input.extend(
            tx.seal(22, &request[..at], &mut [0; 128])
                .unwrap()
                .iter()
                .copied(),
        );
        let mut msg = Vec::new();
        for _ in 0..2 {
            let err = wire
                .resume_handshake(Some(13), Some(&mut rx), &mut msg, |_| {
                    panic!("incomplete request")
                })
                .unwrap_err();
            assert_eq!(err.kind(), ErrorKind::WouldBlock);
            assert_eq!(msg, &request[..at]);
        }
        let tail = [&request[at..], &next].concat();
        wire.io
            .input
            .extend(tx.seal(22, &tail, &mut [0; 128]).unwrap().iter().copied());
        assert!(
            wire.resume_handshake(Some(13), Some(&mut rx), &mut msg, |bytes| {
                assert_eq!(bytes, request);
                Ok(())
            })
            .unwrap()
        );
        wire.message(Some(&mut rx), &mut msg, true).unwrap();
        assert_eq!(msg, next);
        wire.aligned().unwrap();
    }
}

#[test]
fn blocked_finished_preserves_buffered_application_records() {
    let mut io = Pausing::default();
    let (stream, peer) = update_stream(&mut io);
    let mut tx = sender::<_, ChaCha, 32>(&peer.server).unwrap();
    let client = Client::new("localhost", &[], &[], false);
    let mut prepared = client.prepare().unwrap();
    prepared.mode = wire::HandshakeIo::Prior;
    let mut pending = None;
    let finished = [23, 3, 3, 0, 2, 7, 9];
    let e = stream
        .finish(&finished, false, prepared, &mut pending)
        .err()
        .unwrap();
    assert_eq!(e.kind(), ErrorKind::WouldBlock);
    for msg in [b"one", b"two"] {
        io.input
            .extend(tx.seal(23, msg, &mut [0; 64]).unwrap().iter().copied());
    }
    let mut s = handshake::start(&client, &mut io, &mut pending).unwrap();
    let mut out = [0; 6];
    s.read_exact(&mut out).unwrap();
    assert_eq!(&out, b"onetwo");
    assert!(s.transport_mut().output.is_empty());
    s.transport_mut().allowance = usize::MAX;
    s.flush().unwrap();
    assert_eq!(s.transport_mut().output, finished);
}

#[test]
fn queued_finished_keeps_its_record_boundary_before_pending_plaintext() {
    let flight = [20, 3, 3, 0, 1, 1, 23, 3, 3, 0, 3, 5, 6, 7];
    for prefix in 0..flight.len() {
        let mut io = Pausing {
            allowance: prefix,
            zero_write: true,
            ..Default::default()
        };
        let (stream, peer) = update_stream(&mut io);
        let mut prepared = Client::new("localhost", &[], &[], false).prepare().unwrap();
        prepared.mode = wire::HandshakeIo::Prior;
        let mut s = stream.finish(&flight, true, prepared, &mut None).unwrap();
        assert_eq!(s.transport_mut().output, flight[..prefix]);
        let mut data = stream::Pending::default();
        assert_eq!(data.push(b"before"), 6);
        s.seal_pending(&data).unwrap();
        assert_eq!(s.write(b"after").unwrap(), 5);
        assert_eq!(s.flush().unwrap_err().kind(), ErrorKind::WriteZero);
        s.transport_mut().zero_write = false;
        s.transport_mut().allowance = usize::MAX;
        s.flush().unwrap();
        drop(s);
        let (actual, records) = io.output.split_at_mut(flight.len());
        assert_eq!(actual, flight);
        let mut rx = receiver::<_, ChaCha, 32>(&peer.client).unwrap();
        let (one, two) = records.split_at_mut(28);
        assert_eq!(rx.open(one).unwrap(), (23, &b"before"[..]));
        assert_eq!(rx.open(two).unwrap(), (23, &b"after"[..]));
    }
}

#[test]
fn queued_plaintext_is_sealed_once_even_when_the_first_flush_fails() {
    let flight = [20, 3, 3, 0, 1, 1, 23, 3, 3, 0, 3, 5, 6, 7];
    // Include every split inside both application records, and a flush
    // failure after every byte has already been accepted by the socket.
    for prefix in 0..=flight.len() + 28 + 27 {
        let mut io = Pausing {
            allowance: prefix,
            zero_write: true,
            flush_error: Some(ErrorKind::BrokenPipe),
            ..Default::default()
        };
        let (stream, peer) = update_stream(&mut io);
        let client = Client::new("localhost", &[], &[], false);
        let mut prepared = client.prepare().unwrap();
        prepared.mode = wire::HandshakeIo::Buffered;
        assert_eq!(prepared.plaintext.push(b"before"), 6);
        assert_eq!(prepared.plaintext.push(b"after"), 5);
        let mut pending = None;
        let err = stream
            .finish(&flight, true, prepared, &mut pending)
            .err()
            .unwrap();
        assert_eq!(err.kind(), ErrorKind::BrokenPipe);
        assert_eq!(io.output.len(), prefix);
        assert!(pending.as_ref().unwrap().plaintext.is_empty());
        io.zero_write = false;
        io.allowance = usize::MAX;
        let mut s = handshake::start(&client, &mut io, &mut pending).unwrap();
        s.flush().unwrap();
        drop(s);
        let (actual, records) = io.output.split_at_mut(flight.len());
        assert_eq!(actual, flight);
        assert_eq!(records.len(), 55);
        let mut rx = receiver::<_, ChaCha, 32>(&peer.client).unwrap();
        let (one, two) = records.split_at_mut(28);
        assert_eq!(rx.open(one).unwrap(), (23, &b"before"[..]));
        assert_eq!(rx.open(two).unwrap(), (23, &b"after"[..]));
    }
}

fn sample_finished_flight() -> [u8; 80] {
    let mut flight: [u8; 80] = std::array::from_fn(|i| i as u8);
    flight[..5].copy_from_slice(&[22, 3, 3, 0, 32]);
    flight[37..43].copy_from_slice(wire::CCS);
    flight[43..48].copy_from_slice(&[22, 3, 3, 0, 32]);
    flight
}

#[test]
fn full_tls12_retries_keep_the_first_incomplete_record_separate() {
    struct Sink(usize);
    impl Write for Sink {
        fn write(&mut self, _: &[u8]) -> Result<usize> {
            panic!("expected a vectored flight")
        }
        fn write_vectored(&mut self, data: &[io::IoSlice<'_>]) -> Result<usize> {
            let flight = sample_finished_flight();
            let mut start = self.0;
            let mut slices = data.iter();
            for end in [37, 43, 80] {
                if start < end {
                    assert_eq!(&**slices.next().unwrap(), &flight[start..end]);
                    start = end;
                }
            }
            assert!(slices.next().is_none());
            self.0 += 1;
            Ok(1)
        }
        fn flush(&mut self) -> Result<()> {
            Ok(())
        }
    }
    let mut socket = Sink(0);
    let mut output = wire::HandshakeWrite::default();
    output
        .send_finished(
            &mut socket,
            &sample_finished_flight(),
            false,
            &mut wire::HandshakeIo::Prior,
        )
        .unwrap();
    assert_eq!(socket.0, 80);
}

#[test]
fn zero_writes_during_finished_preserve_the_ciphertext_cursor() {
    let sealed = sample_finished_flight();
    for prefix in [0, 3, 6, 12, 48, 79] {
        let mut io = Pausing {
            allowance: prefix,
            zero_write: true,
            ..Pausing::default()
        };
        let mut output = wire::HandshakeWrite::default();
        for mut mode in [
            wire::HandshakeIo::Prior,
            wire::HandshakeIo::Buffered,
            wire::HandshakeIo::Flush,
        ] {
            let drain = mode == wire::HandshakeIo::Flush;
            let err = output
                .send_finished(&mut io, &sealed, false, &mut mode)
                .unwrap_err();
            assert_eq!(err.kind(), ErrorKind::WriteZero);
            assert_eq!(mode == wire::HandshakeIo::Yielded, !drain);
            assert_eq!(io.output, &sealed[..prefix]);
            assert!(!output.complete);
        }
        io.allowance = sealed.len();
        output
            .send_finished(&mut io, &sealed, false, &mut wire::HandshakeIo::Flush)
            .unwrap();
        assert_eq!(io.output, sealed);
        assert!(output.complete);
    }
}

#[test]
fn finished_retries_only_the_unsent_ciphertext() {
    let mut socket = Pausing::default();
    let mut output = wire::HandshakeWrite::default();
    let sealed = sample_finished_flight();
    for chunk in [3, 3, 5, 21] {
        socket.allowance = chunk;
        socket.write_error = Some(ErrorKind::TimedOut);
        assert_eq!(
            output
                .send_finished(&mut socket, &sealed, false, &mut wire::HandshakeIo::Prior)
                .unwrap_err()
                .kind(),
            ErrorKind::TimedOut
        );
        assert_eq!(socket.output, &sealed[..socket.output.len()]);
    }
    socket.allowance = sealed.len();
    socket.flush_error = Some(ErrorKind::Interrupted);
    assert_eq!(
        output
            .send_finished(&mut socket, &sealed, false, &mut wire::HandshakeIo::Prior)
            .unwrap_err()
            .kind(),
        ErrorKind::Interrupted
    );
    output
        .send_finished(&mut socket, &sealed, false, &mut wire::HandshakeIo::Prior)
        .unwrap();
    assert_eq!(socket.output, sealed);
}

#[test]
fn borrow_complete_requests_and_reassemble_split_requests() {
    let request = [13, 0, 0, 8, 1, 1, 0, 2, 4, 3, 0, 0];
    let done = [14, 0, 0, 0];
    for split in 0..=request.len() {
        let mut input = Vec::new();
        if split != 0 {
            input.extend([22, 3, 3, 0, split as u8]);
            input.extend_from_slice(&request[..split]);
        }
        input.extend([22, 3, 3, 0, (request.len() - split + done.len()) as u8]);
        input.extend_from_slice(&request[split..]);
        input.extend(done);
        let mut wire = Wire::new(input.as_slice());
        let mut scratch = Vec::new();
        assert!(
            wire.consume_handshake(Some(13), None, &mut scratch, |msg| {
                assert_eq!(msg, request);
                parse::request12(&msg[4..])
            })
            .unwrap()
        );
        if split == 0 || split == request.len() {
            assert_eq!(scratch.capacity(), 0);
        }
        assert!(
            !wire
                .consume_handshake(Some(13), None, &mut scratch, |_| panic!("expected Done"))
                .unwrap()
        );
        wire.message(None, &mut scratch, false).unwrap();
        assert_eq!(scratch, done);
        wire.aligned().unwrap();
    }
}

#[test]
fn malformed_certificate_request_fields_preserve_alerts() {
    for (body, suffix) in [
        (&[0][..], r#"IllegalEmptyList("ClientCertificateTypes")"#),
        (&[1, 1, 0, 2, 4, 3, 0, 2, 0, 0], "IllegalEmptyValue"),
        (&[1, 1, 0, 2, 4, 3, 0, 1, 1], r#"MissingData("u16")"#),
        (&[1, 1, 0, 2, 4, 3, 0, 3, 0, 2, 1], "MessageTooShort"),
    ] {
        let err = parse::request12(body).unwrap_err();
        assert!(err.to_string().ends_with(suffix), "{err}");
        assert_eq!(alert::reply(&err), Some(50));
    }
    for (ext, suffix, code) in [
        (
            &[0, 27, 0, 1, 0][..],
            r#"IllegalEmptyList("CertificateCompressionAlgorithms")"#,
            50,
        ),
        (
            &[0, 27, 0, 2, 1, 0],
            r#"MissingData("CertificateCompressionAlgorithm")"#,
            50,
        ),
        (&[0, 47, 0, 4, 0, 2, 0, 0], "IllegalEmptyValue", 50),
        (&[0, 13, 0, 1], "MessageTooShort", 50),
        (&[0, 64, 0, 0, 0, 13, 0, 0], "DuplicateExtension(13)", 47),
        (
            &[255, 255, 0, 0, 0, 1, 0, 0, 255, 255, 0, 0],
            "DuplicateExtension(65535)",
            47,
        ),
    ] {
        let mut req = vec![0, 0, (8 + ext.len()) as u8, 0, 13, 0, 4, 0, 2, 4, 3];
        req.extend_from_slice(ext);
        let err = parse::request(&req).unwrap_err();
        assert!(err.to_string().ends_with(suffix), "{err}");
        assert_eq!(alert::reply(&err), Some(code));
    }
    parse::request(&[0, 0, 15, 0, 13, 0, 4, 0, 2, 4, 3, 0, 27, 0, 3, 2, 0, 1]).unwrap();
}

#[test]
fn certificate_request_signature_filters_and_alerts() {
    fn check(request: &[u8], code: u8, message: &str) {
        let err = parse::request(request).unwrap_err();
        assert_eq!(err.kind(), ErrorKind::InvalidData);
        assert!(err.to_string().ends_with(message), "{err}");
        assert_eq!(alert::reply(&err), Some(code));
    }
    let incompatible = "NoCertificateRequestSignatureSchemesInCommon";
    check(&[0, 0, 0], 40, incompatible);
    check(&[0, 0, 6, 0, 13, 0, 2, 0, 0], 50, "NoSignatureSchemes");
    check(
        &[1, 1, 0, 8, 0, 13, 0, 4, 0, 2, 4, 3],
        50,
        "InvalidCertRequest",
    );
    let mut req = [0, 0, 8, 0, 13, 0, 4, 0, 2, 4, 3];
    for pair in [[0, 3], [1, 3], [2, 3], [3, 3], [4, 0], [4, 1], [4, 2]] {
        req[9..].copy_from_slice(&pair);
        check(&req, 40, incompatible);
    }
    // A compatible algorithm for certificate signatures cannot replace
    // the separate list of schemes offered for CertificateVerify.
    check(
        &[0, 0, 16, 0, 50, 0, 4, 0, 2, 4, 3, 0, 13, 0, 4, 0, 2, 4, 1],
        40,
        incompatible,
    );
    parse::request(&[0, 0, 10, 0, 13, 0, 6, 0, 4, 4, 1, 8, 4]).unwrap();
}

#[test]
fn certificate_request_needs_one_signature_list_and_empty_context() {
    let mut req = vec![0, 0, 8, 0, 13, 0, 4, 0, 2, 4, 3];
    parse::request(&req).unwrap();
    for n in 0..req.len() {
        assert!(parse::request(&req[..n]).is_err());
    }
    req[4] = 50;
    assert!(parse::request(&req).is_err());
    req[4] = 13;
    req[2] = 16;
    req.extend_from_within(3..);
    assert!(parse::request(&req).is_err());
    req[4] = 50;
    parse::request(&req).unwrap();
    req.splice(0..1, [1, 7]);
    assert!(parse::request(&req).is_err());
}

#[test]
fn handshake_buffer_grows_in_steps_without_losing_the_next_record() {
    // Sizes include the five-byte TLS header. Cross each allocation
    // boundary with the next header already partly read.
    let sizes = [4094u16, 4097, 8192, 8193, 9];
    let mut bytes = Vec::new();
    for size in sizes {
        bytes.extend([22, 3, 3]);
        bytes.extend((size - 5).to_be_bytes());
        bytes.extend([13, 0]);
        bytes.extend((size - 9).to_be_bytes());
        bytes.resize(bytes.len() + usize::from(size - 9), 7);
    }
    // Exercise both the buffered record interface and streaming directly
    // into the destination when it owns one complete cleartext message.
    for buffered in [true, false] {
        let mut wire = Wire::new(bytes.as_slice());
        let mut msg = Vec::new();
        for size in sizes {
            if buffered {
                wire.record(
                    None,
                    wire::Phase::Handshake {
                        allow_ccs: true,
                        partial: false,
                    },
                )
                .unwrap();
            }
            wire.message(None, &mut msg, true).unwrap();
            assert_eq!(msg.len() + 5, usize::from(size));
            assert_eq!(msg[0], 13);
            assert!(msg[4..].iter().all(|b| *b == 7));
            if !buffered {
                assert_eq!(wire.buf.capacity(), 4096);
                continue;
            }
            match size {
                4094 => assert_eq!(wire.buf.len(), 4096),
                4097 | 8192 => assert_eq!(wire.buf.len(), 8192),
                _ => assert!(wire.buf.len() >= wire::MAX),
            }
        }
    }
}

#[test]
fn read_ahead_survives_buffer_growth_and_compaction() {
    let mut bytes = vec![22, 3, 3, 0, 4, 8, 0, 0, 0, 22, 3, 3, 64, 0, 11, 0, 63, 252];
    bytes.resize(14 + wire::MAX, 9);
    bytes.extend([22, 3, 3, 0, 4, 20, 0, 0, 0]);
    let mut wire = Wire::new(bytes.as_slice());
    let mut msg = vec![];
    for (kind, len) in [(8, 4), (11, wire::MAX), (20, 4)] {
        wire.message(None, &mut msg, true).unwrap();
        assert_eq!((msg[0], msg.len()), (kind, len));
    }
}

#[test]
fn empty_application_fragments_are_bounded_and_reset_by_data() {
    let empty = [23, 3, 3, 0, 0];
    let mut input = empty.repeat(32);
    input.extend([23, 3, 3, 0, 1, 7]);
    input.extend(empty.repeat(33));
    let mut wire = Wire::new(input.as_slice());
    for i in 0..65 {
        assert_eq!(wire.record(None, wire::Phase::Application).unwrap(), 23);
        assert_eq!(wire.pending.len(), usize::from(i == 32));
        wire.pending = 0..0;
    }
    assert!(wire.record(None, wire::Phase::Application).is_err());
}

// A nonblocking socket may stop in a record header, in ciphertext, or
// between fragments of a single post-handshake message.
#[derive(Default)]
struct Pausing {
    input: VecDeque<u8>,
    on_empty: Option<io::Result<usize>>,
    output: Vec<u8>,
    allowance: usize,
    zero_write: bool,
    write_error: Option<ErrorKind>,
    flush_error: Option<ErrorKind>,
}

impl Read for Pausing {
    fn read(&mut self, out: &mut [u8]) -> Result<usize> {
        if self.input.is_empty() {
            return self
                .on_empty
                .take()
                .unwrap_or_else(|| Err(ErrorKind::WouldBlock.into()));
        }
        let count = out.len().min(self.input.len());
        for slot in &mut out[..count] {
            *slot = self.input.pop_front().unwrap();
        }
        Ok(count)
    }
}
impl Write for Pausing {
    fn write(&mut self, data: &[u8]) -> Result<usize> {
        if self.allowance == 0 {
            if self.zero_write {
                return Ok(0);
            }
            return Err(self.write_error.unwrap_or(ErrorKind::WouldBlock).into());
        }
        let n = data.len().min(self.allowance);
        self.allowance -= n;
        self.output.extend_from_slice(&data[..n]);
        Ok(n)
    }
    fn write_vectored(&mut self, data: &[io::IoSlice<'_>]) -> Result<usize> {
        if !self.zero_write {
            return self.write(data.first().map_or(&[], |part| &part[..]));
        }
        assert!((1..=64).contains(&data.len()));
        let mut sent = 0;
        for part in data {
            let n = self.write(part)?;
            sent += n;
            if n < part.len() {
                break;
            }
        }
        Ok(sent)
    }
    fn flush(&mut self) -> Result<()> {
        self.flush_error
            .take()
            .map_or(Ok(()), |kind| Err(kind.into()))
    }
}
#[test]
fn change_cipher_retries_at_every_record_split() {
    // ServerHelloDone split across records must still be recognized as
    // misplaced after a pause in either the header or body.
    let misplaced = [22, 3, 3, 0, 1, 14, 22, 3, 3, 0, 3, 0, 0, 0];
    for input in [wire::CCS, misplaced.as_slice()] {
        for split in 0..input.len() {
            let mut socket = Pausing::default();
            socket.input.extend(&input[..split]);
            let mut wire = Wire::new(&mut socket);
            let mut scratch = vec![];
            for _ in 0..2 {
                assert_eq!(
                    wire.resume_change_cipher(&mut scratch).unwrap_err().kind(),
                    ErrorKind::WouldBlock
                );
            }
            wire.io.input.extend(&input[split..]);
            let result = wire.resume_change_cipher(&mut scratch);
            if input == wire::CCS {
                result.unwrap();
                wire.aligned().unwrap();
            } else {
                assert_eq!(
                    result.unwrap_err().to_string(),
                    "received unexpected message: got Handshake when expecting ChangeCipherSpec"
                );
            }
        }
    }
}

fn paused(io: &mut Pausing) -> Stream<&mut Pausing> {
    use super::super::record::Version::Tls12;
    let traffic = stream::Traffic {
        tx: Sender::new(Tls12, &[1; 32], [0; 12], 0).unwrap(),
        rx: Receiver::new(Tls12, &[2; 32], [0; 12], 0).unwrap(),
        app: None,
    };
    Stream::new(
        Wire::new(io),
        stream::Channel::ChaCha(traffic),
        &Client::new("localhost", &[], &[], false),
        stream::Negotiated {
            suite: 0xcca8,
            group: hello::X25519,
            resumed: false,
            retried: false,
            alpn: None,
            tickets: None,
        },
    )
}

#[test]
fn transport_read_failures_retain_each_partial_record() {
    use super::super::record::Version::Tls12;
    let mut tx = Sender::<ChaCha>::new(Tls12, &[2; 32], [0; 12], 0).unwrap();
    let mut buf = [0; 64];
    let frame = tx.seal(23, b"hello", &mut buf).unwrap();
    for split in 0..frame.len() {
        let mut socket = Pausing::default();
        socket.input.extend(&frame[..split]);
        let mut s = paused(&mut socket);
        let mut data = [0; 5];
        for kind in [
            ErrorKind::ConnectionReset,
            ErrorKind::InvalidData,
            ErrorKind::UnexpectedEof,
        ] {
            s.transport_mut().on_empty = Some(Err(io::Error::new(kind, "transport")));
            let err = s.read(&mut data).unwrap_err();
            assert_eq!(err.kind(), kind);
            assert_eq!(err.to_string(), "transport");
            assert!(s.transport().input.is_empty());
        }
        for _ in 0..2 {
            s.transport_mut().on_empty = Some(Ok(0));
            let err = s.read(&mut data).unwrap_err();
            assert_eq!(err.kind(), ErrorKind::UnexpectedEof);
            assert!(err.to_string().contains("close_notify"));
        }
        s.transport_mut().input.extend(&frame[split..]);
        s.read_exact(&mut data).unwrap();
        assert_eq!(&data, b"hello");
        assert!(s.transport().output.is_empty());
    }
}

#[test]
fn transport_error_does_not_mask_a_later_tls_error() {
    let mut socket = Pausing {
        on_empty: Some(Err(ErrorKind::InvalidData.into())),
        allowance: usize::MAX,
        ..Default::default()
    };
    let mut s = paused(&mut socket);
    assert_eq!(s.read(&mut [0]).unwrap_err().kind(), ErrorKind::InvalidData);
    assert!(s.transport().output.is_empty());
    s.transport_mut().input.push_back(0);
    assert_eq!(s.read(&mut [0]).unwrap_err().kind(), ErrorKind::InvalidData);
    assert!(!s.transport().output.is_empty());
    assert_eq!(
        s.read(&mut [0]).unwrap_err().to_string(),
        "received corrupt message of type InvalidContentType"
    );
}

#[test]
fn large_record_does_not_change_the_next_empty_buffer_read() {
    use super::super::record::Version::Tls12;
    let mut tx = Sender::<ChaCha>::new(Tls12, &[2; 32], [0; 12], 0).unwrap();
    let mut io = Pausing::default();
    let mut packet = vec![0; wire::MAX + 32];
    let mut out = vec![0; wire::MAX];
    let mut s = paused(&mut io);
    for _ in 0..2 {
        s.transport_mut()
            .input
            .extend(tx.seal(23, &[1; wire::MAX], &mut packet).unwrap().iter());
        assert_eq!(s.read(&mut out).unwrap(), wire::MAX);
        assert!(out.iter().all(|&b| b == 1));
        for byte in [2, 3] {
            s.transport_mut()
                .input
                .extend(tx.seal(23, &[byte; 3000], &mut packet).unwrap().iter());
        }
        // Both could fit in the retained allocation. The initial 4 KiB
        // read contains just one complete record and part of the second.
        assert_eq!(s.read(&mut out).unwrap(), 3000);
        assert_eq!(&out[..3000], &[2; 3000]);
        assert_eq!(s.transport().input.len(), 2 * (3000 + 21) - 4096);
        assert_eq!(s.read(&mut out).unwrap(), 3000);
        assert_eq!(&out[..3000], &[3; 3000]);
    }
}

#[test]
fn partial_response_keeps_its_read_window_across_a_timeout() {
    use super::super::record::Version::Tls12;
    let mut tx = Sender::<ChaCha>::new(Tls12, &[2; 32], [0; 12], 0).unwrap();
    let mut io = Pausing {
        on_empty: Some(Err(ErrorKind::TimedOut.into())),
        ..Default::default()
    };
    let mut packet = [0; 4600];
    let a = tx.seal(23, &[1; 4500], &mut packet).unwrap();
    io.input.extend(&a[..4096]);
    let mut s = paused(&mut io);
    let mut out = [0; 10000];
    assert_eq!(s.read(&mut out).unwrap_err().kind(), ErrorKind::TimedOut);
    s.transport_mut().input.extend(&a[4096..]);
    for part in [&[2; 2000][..], &[3; 2800]] {
        s.transport_mut()
            .input
            .extend(tx.seal(23, part, &mut packet).unwrap().iter());
    }
    assert_eq!(s.read(&mut out).unwrap(), 6500);
    assert_eq!(&out[..4500], &[1; 4500]);
    assert_eq!(&out[4500..6500], &[2; 2000]);
    assert_eq!(s.read(&mut out).unwrap(), 2800);
    assert_eq!(&out[..2800], &[3; 2800]);
}

#[test]
fn coalesced_plaintext_stops_before_a_partial_record() {
    use super::super::record::Version::Tls12;
    let mut tx = Sender::<ChaCha>::new(Tls12, &[2; 32], [0; 12], 0).unwrap();
    let mut packet = [0; 128];
    let mut first = Vec::new();
    for data in [b"one".as_slice(), b"second", b"3"] {
        first.extend_from_slice(tx.seal(23, data, &mut packet).unwrap());
    }
    let last = tx.seal(23, b"last", &mut packet).unwrap();
    for split in 0..last.len() {
        let mut io = Pausing::default();
        io.input.extend(&first);
        io.input.extend(&last[..split]);
        // Any speculative transport read would take this error.
        io.on_empty = Some(Err(ErrorKind::TimedOut.into()));
        let mut s = paused(&mut io);
        let mut out = [0; 64];
        assert_eq!(s.read(&mut []).unwrap(), 0);
        assert_eq!(s.read(&mut out[..2]).unwrap(), 2);
        assert_eq!(s.read(&mut out[2..]).unwrap(), 8);
        assert_eq!(&out[..10], b"onesecond3");
        assert_eq!(s.read(&mut out).unwrap_err().kind(), ErrorKind::TimedOut);
        s.transport_mut().input.extend(&last[split..]);
        assert_eq!(s.read(&mut out).unwrap(), 4);
        assert_eq!(&out[..4], b"last");
    }
}

#[test]
fn coalesced_close_preserves_buffered_bytes_and_stops_input() {
    use super::super::record::Version::Tls12;
    let mut tx = Sender::<ChaCha>::new(Tls12, &[2; 32], [0; 12], 0).unwrap();
    let mut io = Pausing::default();
    for (kind, data) in [
        (23, b"hi".as_slice()),
        (23, b"!"),
        (21, &[1, 0]),
        (23, b"ignored"),
    ] {
        io.input
            .extend(tx.seal(kind, data, &mut [0; 64]).unwrap().iter());
    }
    let mut s = paused(&mut io);
    let mut out = [0; 16];
    assert_eq!(s.read(&mut out[..1]).unwrap(), 1);
    assert_eq!(s.read(&mut out[1..]).unwrap(), 2);
    assert_eq!(&out[..3], b"hi!");
    assert_eq!(s.read(&mut out).unwrap(), 0);
    assert_eq!(s.read(&mut out).unwrap(), 0);
}

#[test]
fn empty_io_preserves_plaintext_at_every_record_split() {
    use super::super::record::Version::Tls12;
    let mut tx = Sender::<ChaCha>::new(Tls12, &[2; 32], [0; 12], 0).unwrap();
    let mut buf = [0; 64];
    let frame = tx.seal(23, b"hello", &mut buf).unwrap();
    for split in 0..=frame.len() {
        for write in [false, true] {
            let mut socket = Pausing::default();
            socket.input.extend(&frame[..split]);
            let mut s = paused(&mut socket);
            if write {
                assert_eq!(s.write(&[]).unwrap(), 0);
            } else if split < frame.len() {
                assert_eq!(s.read(&mut []).unwrap_err().kind(), ErrorKind::WouldBlock);
            } else {
                assert_eq!(s.read(&mut []).unwrap(), 0);
            }
            assert!(s.transport().input.is_empty());
            s.transport_mut().input.extend(&frame[split..]);
            assert_eq!(s.write(&[]).unwrap(), 0);
            assert!(s.transport().input.is_empty());
            assert_eq!(s.read(&mut []).unwrap(), 0);
            let mut data = [0; 5];
            s.read_exact(&mut data).unwrap();
            assert_eq!(&data, b"hello");
            assert!(s.transport().output.is_empty());
            assert_eq!(s.read(&mut data).unwrap_err().kind(), ErrorKind::WouldBlock);
        }
    }
}

#[test]
fn buffered_reads_precede_a_blocked_output_drain() {
    use super::super::record::Version::Tls12;
    let mut tx = Sender::<ChaCha>::new(Tls12, &[2; 32], [0; 12], 0).unwrap();
    let mut socket = Pausing::default();
    for msg in [b"one", b"two"] {
        socket
            .input
            .extend(tx.seal(23, msg, &mut [0; 64]).unwrap().iter().copied());
    }
    let mut s = paused(&mut socket);
    let mut buf = [0; 3];
    assert_eq!(s.read(&mut buf[..1]).unwrap(), 1);
    assert_eq!(s.write(b"request").unwrap(), 7);
    assert_eq!(s.write(&[]).unwrap_err().kind(), ErrorKind::WouldBlock);
    assert_eq!(s.read(&mut []).unwrap(), 0);
    assert_eq!(s.read(&mut buf[1..]).unwrap(), 2);
    assert_eq!(&buf, b"one");
    // The second record is already on the wire. A stalled output drain
    // must not hide it, even after the first plaintext buffer runs out.
    assert_eq!(s.read(&mut []).unwrap(), 0);
    s.read_exact(&mut buf).unwrap();
    assert_eq!(&buf, b"two");
    assert!(s.transport().output.is_empty());
    assert_eq!(s.read(&mut []).unwrap_err().kind(), ErrorKind::WouldBlock);
    s.transport_mut().allowance = usize::MAX;
    s.flush().unwrap();
    assert!(!s.transport().output.is_empty());
}

#[test]
fn duplex_writes_share_the_limit_and_keep_record_order() {
    use super::super::record::Version::Tls12;
    let data = vec![0x5a; 65536];
    for (first, extra) in [(0, 0), (3, 0), (0, 3), (3, 7), (0, 23)] {
        let mut io = Pausing {
            allowance: first,
            ..Default::default()
        };
        let mut s = paused(&mut io);
        assert_eq!(s.write(b"one").unwrap(), 3);
        let mut peer = Sender::<ChaCha>::new(Tls12, &[2; 32], [0; 12], 0).unwrap();
        s.transport_mut().input.extend(
            peer.seal(23, b"reply", &mut [0; 64])
                .unwrap()
                .iter()
                .copied(),
        );
        s.transport_mut().allowance = extra;
        let n = s.write(&data).unwrap();
        // One 24-byte record less the prefix already written.
        assert_eq!(n, 65536 - (24 - first - extra));
        assert_eq!(s.transport().output.len(), first + extra);
        let mut reply = [0; 5];
        s.read_exact(&mut reply).unwrap();
        assert_eq!(&reply, b"reply");
        assert_eq!(s.flush().unwrap_err().kind(), ErrorKind::WouldBlock);
        s.transport_mut().allowance = usize::MAX;
        s.write_all(&data[n..]).unwrap();
        s.flush().unwrap();
        drop(s);
        let mut normal = Pausing {
            allowance: usize::MAX,
            ..Default::default()
        };
        let mut expected = paused(&mut normal);
        expected.write_all(b"one").unwrap();
        expected.write_all(&data[..n]).unwrap();
        expected.write_all(&data[n..]).unwrap();
        expected.flush().unwrap();
        drop(expected);
        assert_eq!(io.output, normal.output);
    }
}

#[test]
fn zero_write_keeps_the_shared_limit_and_record_order() {
    let data = vec![0x5a; 65536];
    for first in [0, 3, 23] {
        let mut io = Pausing {
            allowance: first,
            zero_write: true,
            ..Default::default()
        };
        let mut s = paused(&mut io);
        assert_eq!(s.write(b"one").unwrap(), 3);
        assert_eq!(s.read(&mut [0]).unwrap_err().kind(), ErrorKind::WouldBlock);
        assert_eq!(s.flush().unwrap_err().kind(), ErrorKind::WriteZero);
        let accepted = s.write(&data).unwrap();
        assert_eq!(accepted, 65536 - (24 - first));
        assert_eq!(s.write(b"full").unwrap(), 0);
        // Cross a record boundary and stop inside the next record header.
        s.transport_mut().allowance = 24 - first + 2;
        assert_eq!(s.flush().unwrap_err().kind(), ErrorKind::WriteZero);
        s.transport_mut().allowance = usize::MAX;
        s.write_all(&data[accepted..]).unwrap();
        s.flush().unwrap();
        drop(s);

        let mut normal = Pausing {
            allowance: usize::MAX,
            ..Default::default()
        };
        let mut expected = paused(&mut normal);
        expected.write_all(b"one").unwrap();
        expected.write_all(&data[..accepted]).unwrap();
        expected.write_all(&data[accepted..]).unwrap();
        expected.flush().unwrap();
        drop(expected);
        assert_eq!(io.output, normal.output);
    }
}

#[test]
fn zero_write_retries_across_vectored_batches() {
    let mut io = Pausing {
        zero_write: true,
        ..Default::default()
    };
    let mut normal = Pausing {
        allowance: usize::MAX,
        ..Default::default()
    };
    let mut s = paused(&mut io);
    let mut expected = paused(&mut normal);
    for byte in 0..130 {
        assert_eq!(s.write(&[byte]).unwrap(), 1);
        expected.write_all(&[byte]).unwrap();
    }
    // Stop exactly at the batch boundary, then split the next record.
    for allowance in [64 * 22, 3, 22] {
        s.transport_mut().allowance = allowance;
        assert_eq!(s.flush().unwrap_err().kind(), ErrorKind::WriteZero);
    }
    s.transport_mut().allowance = usize::MAX;
    s.flush().unwrap();
    assert_eq!(s.transport().output, expected.transport().output);
}

#[test]
fn zero_write_does_not_forget_a_previous_read_eof() {
    let mut io = Pausing {
        on_empty: Some(Ok(0)),
        zero_write: true,
        ..Default::default()
    };
    let mut s = paused(&mut io);
    assert_eq!(
        s.read(&mut [0]).unwrap_err().kind(),
        ErrorKind::UnexpectedEof
    );
    assert_eq!(s.read(&mut [0]).unwrap_err().kind(), ErrorKind::WouldBlock);
    assert_eq!(s.write(b"a").unwrap(), 1);
    assert_eq!(s.read(&mut []).unwrap(), 0);
    assert_eq!(
        s.read(&mut [0]).unwrap_err().kind(),
        ErrorKind::UnexpectedEof
    );
}

#[test]
fn empty_write_processes_close_notify_once() {
    use super::super::record::Version::Tls12;
    let mut tx = Sender::<ChaCha>::new(Tls12, &[2; 32], [0; 12], 0).unwrap();
    let mut socket = Pausing::default();
    socket
        .input
        .extend(tx.seal(21, &[1, 0], &mut [0; 64]).unwrap().iter().copied());
    let mut s = paused(&mut socket);
    assert_eq!(s.write(&[]).unwrap(), 0);
    assert!(s.transport().input.is_empty());
    s.transport_mut().input.push_back(1);
    assert_eq!(s.read(&mut []).unwrap(), 0);
    assert_eq!(s.write(&[]).unwrap(), 0);
    assert_eq!(s.read(&mut [0]).unwrap(), 0);
    assert_eq!(s.transport().input.len(), 1);
    assert!(s.transport().output.is_empty());
}

#[test]
fn buffered_handshake_writes_keep_record_boundaries_and_resume_once() {
    // Use a normally established connection as a byte-for-byte reference.
    // The second write spans a record and the third reaches the 64 KiB cap.
    let payload: Vec<_> = (0..65537).map(|i| (i % 251) as u8).collect();
    let parts = [&payload[..3], &payload[3..16388], &payload[16388..65536]];
    let mut normal = Pausing {
        allowance: usize::MAX,
        ..Default::default()
    };
    let mut reference = paused(&mut normal);
    for part in parts {
        reference.write_all(part).unwrap();
    }
    reference.write_all(b"end").unwrap();
    reference.flush().unwrap();
    drop(reference);

    const FIRST: usize = 3 + 21;
    const SECOND: usize = FIRST + 16384 + 21;
    for allowance in [
        0,
        3,
        FIRST - 1,
        FIRST,
        FIRST + 1,
        SECOND - 1,
        SECOND,
        SECOND + 1,
    ] {
        let mut io = Pausing {
            allowance,
            ..Default::default()
        };
        let mut s = paused(&mut io);
        let mut pending = stream::Pending::default();
        assert_eq!(pending.push(&[]), 0);
        assert!(pending.is_empty());
        assert_eq!(pending.push(parts[0]), 3);
        assert_eq!(pending.push(parts[1]), 16385);
        assert_eq!(pending.push(&payload[16388..]), parts[2].len());
        assert_eq!(pending.push(b"overflow"), 0);
        s.seal_pending(&pending).unwrap();
        drop(pending);
        assert!(s.transport().output.is_empty());
        assert_eq!(s.drain_pending().unwrap_err().kind(), ErrorKind::WouldBlock);
        assert_eq!(s.transport().output, normal.output[..allowance]);
        assert_eq!(s.write(b"end").unwrap_err().kind(), ErrorKind::WouldBlock);
        s.transport_mut().allowance = usize::MAX;
        s.write_all(b"end").unwrap();
        s.flush().unwrap();
        drop(s);
        assert_eq!(io.output, normal.output);
    }
}

#[test]
fn dropping_a_partial_handshake_does_not_send_buffered_plaintext() {
    let mut io = Pausing {
        allowance: usize::MAX,
        ..Default::default()
    };
    io.input.extend([21, 3, 3]);
    let connector = Arc::new(Connector::default());
    let mut s = connector.open("localhost", &mut io).unwrap();
    assert_eq!(s.write(b"queued").unwrap(), 6);
    let sent = s.transport().output.len();
    assert_eq!(s.transport().output[0], 22);
    assert_eq!(s.write(b"retry").unwrap_err().kind(), ErrorKind::WouldBlock);
    assert_eq!(s.transport().output.len(), sent);
    drop(s);
    assert_eq!(io.output.len(), sent);
}

#[test]
fn partial_writes_retain_ciphertext_and_sequence() {
    use super::super::record::Version::Tls12;
    let mut io = Pausing {
        allowance: 3,
        ..Default::default()
    };
    let mut s = paused(&mut io);
    assert_eq!(s.write(b"one").unwrap(), 3);
    assert_eq!(s.write(b"two").unwrap_err().kind(), ErrorKind::WouldBlock);
    s.transport_mut().allowance = 2;
    assert_eq!(s.flush().unwrap_err().kind(), ErrorKind::WouldBlock);
    s.transport_mut().allowance = usize::MAX;
    s.write_all(b"two").unwrap();
    s.flush().unwrap();
    drop(s);
    let mut rx = Receiver::<ChaCha>::new(Tls12, &[1; 32], [0; 12], 0).unwrap();
    assert_eq!(io.output.len(), 48);
    for (wire, expected) in io
        .output
        .as_chunks_mut::<24>()
        .0
        .iter_mut()
        .zip([b"one", b"two"])
    {
        let (kind, body) = rx.open(wire).unwrap();
        assert_eq!(kind, 23);
        assert_eq!(body, expected);
    }
}

#[test]
fn accepted_write_retains_only_the_unsent_tail_after_a_transport_error() {
    use super::super::record::Version::Tls12;
    let mut io = Pausing {
        allowance: 3,
        write_error: Some(ErrorKind::BrokenPipe),
        ..Default::default()
    };
    let mut s = paused(&mut io);
    assert_eq!(s.write(b"one").unwrap(), 3);
    assert_eq!(s.transport_mut().output.len(), 3);
    assert_eq!(s.flush().unwrap_err().kind(), ErrorKind::BrokenPipe);
    s.transport_mut().write_error = Some(ErrorKind::ConnectionReset);
    assert_eq!(
        s.write(b"two").unwrap_err().kind(),
        ErrorKind::ConnectionReset
    );
    assert_eq!(
        s.read(&mut [0]).unwrap_err().kind(),
        ErrorKind::ConnectionReset
    );
    s.transport_mut().allowance = usize::MAX;
    s.write_all(b"two").unwrap();
    s.flush().unwrap();
    drop(s);
    let mut peer = Receiver::<ChaCha>::new(Tls12, &[1; 32], [0; 12], 0).unwrap();
    assert_eq!(io.output.len(), 48);
    for (record, expected) in io
        .output
        .as_chunks_mut::<24>()
        .0
        .iter_mut()
        .zip([b"one", b"two"])
    {
        assert_eq!(peer.open(record).unwrap(), (23, &expected[..]));
    }
}

#[test]
fn transport_flush_failure_does_not_resend_accepted_plaintext() {
    let mut io = Pausing {
        allowance: usize::MAX,
        flush_error: Some(ErrorKind::BrokenPipe),
        ..Default::default()
    };
    let mut s = paused(&mut io);
    assert_eq!(s.write(b"one").unwrap(), 3);
    assert!(s.transport_mut().flush_error.is_none());
    s.transport_mut().flush_error = Some(ErrorKind::ConnectionReset);
    assert_eq!(s.flush().unwrap_err().kind(), ErrorKind::ConnectionReset);
    s.flush().unwrap();
    assert_eq!(s.transport_mut().output.len(), 24);
}

#[test]
fn large_write_resumes_across_record_boundaries() {
    use super::super::record::Version::Tls12;
    let data: Vec<_> = (0..65537).map(|i| (i % 251) as u8).collect();
    const RECORD: usize = 16384 + 21;
    for allowance in [
        0,
        RECORD - 1,
        RECORD,
        RECORD + 1,
        3 * RECORD + 4,
        4 * RECORD - 1,
    ] {
        let mut io = Pausing {
            allowance,
            ..Default::default()
        };
        let mut s = paused(&mut io);
        assert_eq!(s.write(&data).unwrap(), 65536);
        assert_eq!(s.transport_mut().output.len(), allowance);
        assert_eq!(s.write(&[]).unwrap_err().kind(), ErrorKind::WouldBlock);
        assert_eq!(
            s.write(&data[65536..]).unwrap_err().kind(),
            ErrorKind::WouldBlock
        );
        s.transport_mut().allowance = usize::MAX;
        s.write_all(&data[65536..]).unwrap();
        s.flush().unwrap();
        drop(s);
        let mut peer = Receiver::<ChaCha>::new(Tls12, &[1; 32], [0; 12], 0).unwrap();
        assert_eq!(io.output.len(), 4 * RECORD + 22);
        for (frame, plain) in io.output.chunks_mut(RECORD).zip(data.chunks(16384)) {
            assert_eq!(peer.open(frame).unwrap(), (23, plain));
        }
    }
}

#[test]
fn fragmented_hello_request_survives_would_block() {
    use super::super::record::Version::Tls12;
    let mut tx = Sender::<ChaCha>::new(Tls12, &[2; 32], [0; 12], 0).unwrap();
    let mut packet = [0; 64];
    let mut io = Pausing {
        allowance: usize::MAX,
        ..Default::default()
    };
    let mut s = paused(&mut io);
    for fragment in [&[0; 2], &[0; 2]] {
        for byte in tx.seal(22, fragment, &mut packet).unwrap() {
            s.transport_mut().input.push_back(*byte);
            assert_eq!(s.read(&mut [0]).unwrap_err().kind(), ErrorKind::WouldBlock);
        }
    }
    s.transport_mut()
        .input
        .extend(tx.seal(23, b"ok", &mut packet).unwrap().iter().copied());
    let mut data = [0; 2];
    s.read_exact(&mut data).unwrap();
    assert_eq!(&data, b"ok");
    drop(s);
    let mut rx = Receiver::<ChaCha>::new(Tls12, &[1; 32], [0; 12], 0).unwrap();
    let (kind, body) = rx.open(&mut io.output).unwrap();
    assert_eq!(kind, 21);
    assert_eq!(body, [1, 100]);
}

#[test]
fn warning_budget_survives_partial_reads_and_application_data() {
    use super::super::record::Version::Tls12;
    let mut tx = Sender::<ChaCha>::new(Tls12, &[2; 32], [0; 12], 0).unwrap();
    let mut packet = [0; 64];
    let mut io = Pausing::default();
    let mut s = paused(&mut io);
    for value in 1..=4 {
        for &byte in tx.seal(21, &[1, 90], &mut packet).unwrap().iter() {
            s.transport_mut().input.push_back(byte);
            assert_eq!(s.read(&mut [0]).unwrap_err().kind(), ErrorKind::WouldBlock);
        }
        s.transport_mut()
            .input
            .extend(tx.seal(23, &[value], &mut packet).unwrap().iter());
        let mut data = [0];
        s.read_exact(&mut data).unwrap();
        assert_eq!(data, [value]);
    }
    s.transport_mut()
        .input
        .extend(tx.seal(21, &[1, 90], &mut packet).unwrap().iter());
    s.transport_mut()
        .input
        .extend(tx.seal(23, b"x", &mut packet).unwrap().iter());
    let mut out = [0];
    assert_eq!(
        s.read(&mut out).unwrap_err().to_string(),
        "peer misbehaved: TooManyWarningAlertsReceived"
    );
    assert!(s.read(&mut out).is_err());
    assert_eq!(out, [0]);
}

#[test]
fn tls12_warnings_before_change_cipher_count_toward_the_same_limit() {
    use super::super::record::Version::Tls12;
    let mut data = [21, 3, 3, 0, 2, 1, 90].repeat(4);
    data.extend_from_slice(wire::CCS);
    let mut tx = Sender::<ChaCha>::new(Tls12, &[2; 32], [0; 12], 0).unwrap();
    data.extend_from_slice(tx.seal(21, &[1, 90], &mut [0; 64]).unwrap());
    let mut wire = Wire::new(&data[..]);
    wire.change_cipher(&mut vec![]).unwrap();
    let mut rx = Receiver::<ChaCha>::new(Tls12, &[2; 32], [0; 12], 0).unwrap();
    assert_eq!(
        wire.message(Some(&mut rx), &mut vec![], false)
            .unwrap_err()
            .to_string(),
        "peer misbehaved: TooManyWarningAlertsReceived"
    );
}

#[test]
fn tls13_plaintext_alert_exception_ends_with_first_protected_record() {
    use super::super::record::Version::Tls13;
    let receiver = || Receiver::<ChaCha>::new(Tls13, &[2; 32], [0; 12], 0).unwrap();
    let mut wire = Wire::new(&[21, 3, 3, 0, 2, 2, 40][..]);
    wire.select_tls13();
    let mut msg = vec![];
    assert_eq!(
        wire.message(Some(&mut receiver()), &mut msg, true)
            .unwrap_err()
            .to_string(),
        "received fatal alert: HandshakeFailure"
    );

    let mut tx = Sender::<ChaCha>::new(Tls13, &[2; 32], [0; 12], 0).unwrap();
    let mut data = tx.seal(22, &[8, 0, 0, 0], &mut [0; 64]).unwrap().to_vec();
    data.extend_from_slice(&[21, 3, 3, 0, 2, 1, 0]);
    let mut wire = Wire::new(&data[..]);
    wire.select_tls13();
    let mut rx = receiver();
    wire.message(Some(&mut rx), &mut msg, true).unwrap();
    assert_eq!(msg, [8, 0, 0, 0]);
    assert_eq!(
        wire.record(Some(&mut receiver()), wire::Phase::Application)
            .unwrap_err()
            .kind(),
        ErrorKind::InvalidData
    );
}

#[test]
fn plaintext_close_before_finished_never_authenticates_eof() {
    let mut wire = Wire::new(&[21, 3, 3, 0, 2, 1, 0][..]);
    assert_eq!(
        wire.message(None, &mut vec![], true).unwrap_err().kind(),
        ErrorKind::UnexpectedEof
    );
    let mut wire = Wire::new(&[22, 3, 3, 0, 1, 2, 21, 3, 3, 0, 2, 1, 90][..]);
    assert_eq!(
        wire.message(None, &mut vec![], true)
            .unwrap_err()
            .to_string(),
        "peer misbehaved: MessageInterleavedWithHandshakeMessage"
    );
}

#[test]
fn fragmented_authenticated_close_is_permanent() {
    use super::super::record::Version::Tls12;
    let mut tx = Sender::<ChaCha>::new(Tls12, &[2; 32], [0; 12], 0).unwrap();
    let mut packet = [0; 64];
    let mut io = Pausing::default();
    let mut s = paused(&mut io);
    let (last, prefix) = tx
        .seal(21, &[1, 0], &mut packet)
        .unwrap()
        .split_last()
        .unwrap();
    s.transport_mut().input.extend(prefix);
    assert_eq!(s.read(&mut [0]).unwrap_err().kind(), ErrorKind::WouldBlock);
    s.transport_mut().input.push_back(*last);
    s.transport_mut()
        .input
        .extend(tx.seal(23, b"x", &mut packet).unwrap().iter());
    assert_eq!(s.read(&mut [0]).unwrap(), 0);
    assert_eq!(s.read(&mut [0]).unwrap(), 0);
}

#[test]
fn finished_failure_does_not_imply_a_bad_record_tag() {
    use super::super::record::Error as RecordError;
    let finished = alert::bad_finished();
    let record = io::Error::new(ErrorKind::InvalidData, RecordError::BadTag);
    assert_eq!(finished.kind(), record.kind());
    assert_eq!(finished.to_string(), record.to_string());
    assert_eq!(alert::reply(&record), Some(20));
    assert_eq!(alert::reply(&finished), Some(51));
    assert!(!finished.get_ref().unwrap().is::<RecordError>());

    // A resumed TLS 1.2 handshake hasn't switched the write key yet.
    let mut packet = Vec::new();
    let _ = alert::plain(&mut packet, finished);
    assert_eq!(packet, [21, 3, 3, 0, 2, 2, 51]);
}

#[test]
fn handshake_proof_and_certificate_failures_use_distinct_alerts() {
    use x509::Error::*;
    let proof = alert::proof(Signature);
    assert_eq!(proof.to_string(), "invalid peer certificate: BadSignature");
    assert_eq!(alert::reply(&proof), Some(51));
    for (cause, code) in [
        (Signature, 51),
        (Der, 42),
        (InvalidValidity, 45),
        (Version, 46),
        (AlgorithmMismatch, 46),
        (DuplicateExtension, 46),
    ] {
        let err = alert::certificate(cause, 0);
        assert_eq!(err.kind(), ErrorKind::InvalidData);
        assert_eq!(alert::reply(&err), Some(code));
    }
}

#[test]
fn certificate_policy_alerts_preserve_the_rejection_reason() {
    use x509::Error::*;
    for (cause, name) in [
        (Constraint, "NameConstraintViolation"),
        (PathLength, "PathLenConstraintViolated"),
        (CriticalExtension, "UnsupportedCriticalExtension"),
        (EmptyUsage, "EmptyEkuExtension"),
    ] {
        let err = alert::certificate(cause, 0);
        assert_eq!(
            err.to_string(),
            format!("invalid peer certificate: Other(OtherError({name}))")
        );
        let mut bytes = Vec::new();
        let _ = alert::plain(&mut bytes, err);
        assert_eq!(bytes, [21, 3, 3, 0, 2, 2, 46]);
    }
}

#[test]
fn certificate_framing_precedes_context_and_der_validation() {
    let client = Client::new("localhost", &[], &[], false);
    for (data, tls12, suffix, code) in [
        (&[1, 0, 0][..], true, "MessageTooShort", 50),
        (&[1, 0, 1], true, "CertificatePayloadTooLarge", 50),
        (&[0, 1, 0, 1], false, "CertificatePayloadTooLarge", 50),
        (&[0, 0, 4, 0, 0, 0, 1], true, r#"MissingData("u24")"#, 50),
        (&[1, 1, 0, 0, 1], false, "MessageTooShort", 50),
        (&[1, 1, 0, 0, 0], false, "InvalidCertRequest", 50),
        (&[0, 0, 0, 3, 0, 0, 0], false, r#"MissingData("u16")"#, 50),
        (
            &[0, 0, 0, 9, 0, 0, 0, 0, 4, 0, 13, 0, 0],
            false,
            "UnknownCertificateExtension",
            50,
        ),
        (
            &[
                0, 0, 0, 18, 0, 0, 0, 0, 13, 0, 5, 0, 5, 1, 0, 0, 1, 1, 0, 5, 0, 0,
            ],
            false,
            "DuplicateExtension(5)",
            47,
        ),
    ] {
        let err = parse::certificate(data, &client, tls12).err().unwrap();
        assert_eq!(err.kind(), ErrorKind::InvalidData);
        assert!(err.to_string().ends_with(suffix), "{err}");
        assert_eq!(alert::reply(&err), Some(code));
    }
}

#[test]
fn stapled_status_is_nonempty_and_consumes_its_container() {
    for tls12 in [true, false] {
        parse::certificate_status(&[1, 0, 0, 1, 0], tls12).unwrap();
        for (data, suffix) in [
            (&[][..], r#"MissingData("CertificateStatusType")"#),
            (&[0], "InvalidCertificateStatusType"),
            (&[1, 0, 0], r#"MissingData("u24")"#),
            (&[1, 0, 0, 0], r#"IllegalEmptyList("PayloadU24")"#),
            (&[1, 0, 0, 2, 1], "MessageTooShort"),
            (
                &[1, 0, 0, 1, 1, 1],
                if tls12 {
                    r#"TrailingData("HandshakeMessagePayload")"#
                } else {
                    r#"TrailingData("CertificateExtensions")"#
                },
            ),
        ] {
            let err = parse::certificate_status(data, tls12).unwrap_err();
            assert!(err.to_string().ends_with(suffix), "{err}");
            assert_eq!(alert::reply(&err), Some(50));
        }
    }
}

#[test]
fn certificate_list_and_validity_alerts_are_distinct() {
    let client = Client::new("localhost", &[], &[], false);
    for (body, alert_code, message) in [
        (&[0, 0, 0, 0][..], None, "peer sent no certificates"),
        (
            &[0, 0, 0, 5, 0, 0, 0, 0, 0],
            Some(42),
            "invalid peer certificate: BadEncoding",
        ),
    ] {
        let err = parse::certificate(body, &client, false).err().unwrap();
        assert_eq!(err.kind(), ErrorKind::InvalidData);
        assert_eq!(alert::reply(&err), alert_code);
        assert_eq!(err.to_string(), message);
    }
    for (reason, message) in [
        (
            x509::Error::Expired(900),
            "certificate expired: verification time 1000 (UNIX), but certificate is not valid after 900 (100 seconds ago)",
        ),
        (
            x509::Error::NotYetValid(1042),
            "certificate not valid yet: verification time 1000 (UNIX), but certificate is not valid before 1042 (42 seconds in future)",
        ),
    ] {
        let err = alert::certificate(reason, 1000);
        assert_eq!(
            err.to_string(),
            format!("invalid peer certificate: {message}")
        );
        assert_eq!(alert::reply(&err), Some(45));
    }
}

#[test]
fn fatal_alert_keeps_prior_plaintext_and_rejects_later_io() {
    use super::super::record::Version::Tls12;
    let mut tx = Sender::<ChaCha>::new(Tls12, &[2; 32], [0; 12], 0).unwrap();
    let mut io = Pausing {
        allowance: usize::MAX,
        ..Default::default()
    };
    let mut buf = [0; 64];
    for (kind, body) in [(23, b"ok".as_slice()), (21, &[2, 40]), (23, b"ignored")] {
        io.input
            .extend(tx.seal(kind, body, &mut buf).unwrap().iter());
    }
    let mut s = paused(&mut io);
    let mut out = [0; 16];
    let expected = "received fatal alert: HandshakeFailure";
    assert_eq!(s.read(&mut out).unwrap_err().to_string(), expected);
    assert_eq!(out, [0; 16]);
    assert_eq!(s.write(b"new").unwrap_err().to_string(), expected);
    assert_eq!(s.flush().unwrap_err().to_string(), expected);
    assert_eq!(s.read(&mut []).unwrap(), 0);
    assert_eq!(s.read(&mut out).unwrap(), 2);
    assert_eq!(&out[..2], b"ok");
    s.transport_mut().on_empty = Some(Err(ErrorKind::ConnectionReset.into()));
    assert_eq!(
        s.read(&mut out).unwrap_err().kind(),
        ErrorKind::ConnectionReset
    );
    assert_eq!(s.read(&mut out).unwrap_err().to_string(), expected);
    assert!(s.transport().output.is_empty());
}

#[test]
fn record_failure_survives_repeated_reads_and_flush_errors() {
    use super::super::record::{Error as RecordError, Version::Tls12};
    let mut tx = Sender::<ChaCha>::new(Tls12, &[2; 32], [0; 12], 0).unwrap();
    let mut io = Pausing {
        allowance: usize::MAX,
        ..Default::default()
    };
    let mut buf = [0; 64];
    let record = tx.seal(23, b"data", &mut buf).unwrap();
    io.input.extend(record.iter());
    *io.input.back_mut().unwrap() ^= 1;
    let mut s = paused(&mut io);
    let first = s.read(&mut [0]).unwrap_err();
    let sent = s.transport().output.len();
    assert!(sent > 0);
    s.transport_mut().flush_error = Some(ErrorKind::BrokenPipe);
    assert_eq!(s.flush().unwrap_err().kind(), ErrorKind::BrokenPipe);
    for e in [
        first,
        s.write(&[]).unwrap_err(),
        s.flush().unwrap_err(),
        s.read(&mut [0]).unwrap_err(),
    ] {
        assert_eq!(e.kind(), ErrorKind::InvalidData);
        assert_eq!(
            e.get_ref().unwrap().downcast_ref::<RecordError>(),
            Some(&RecordError::BadTag)
        );
    }
    assert_eq!(s.transport().output.len(), sent);
}

#[test]
fn failed_alert_write_keeps_the_protocol_error() {
    use super::super::record::Version::Tls12;
    let mut tx = Sender::<ChaCha>::new(Tls12, &[2; 32], [0; 12], 0).unwrap();
    let mut io = Pausing {
        allowance: 1,
        ..Default::default()
    };
    io.input
        .extend(tx.seal(21, &[0, 40], &mut [0; 64]).unwrap().iter());
    let mut s = paused(&mut io);
    assert_eq!(
        s.read(&mut [0]).unwrap_err().to_string(),
        "received fatal alert: HandshakeFailure"
    );
    assert_eq!(s.transport_mut().output, [21]);
    assert_eq!(
        s.write(b"more").unwrap_err().to_string(),
        "received fatal alert: HandshakeFailure"
    );
    s.transport_mut().allowance = usize::MAX;
    assert_eq!(
        s.flush().unwrap_err().to_string(),
        "received fatal alert: HandshakeFailure"
    );
    assert_eq!(s.transport().output.len(), 23);
    let mut rx = Receiver::<ChaCha>::new(Tls12, &[1; 32], [0; 12], 0).unwrap();
    assert_eq!(
        rx.open(&mut s.transport_mut().output).unwrap(),
        (21, &[2, 47][..])
    );
}

#[test]
fn tls13_alert_uses_the_handshake_write_key_and_optional_ccs() {
    use super::super::record::Version::Tls13;
    for ccs in [false, true] {
        let mut tx = Sender::<ChaCha>::new(Tls13, &[1; 32], [0; 12], 0).unwrap();
        let mut rx = Receiver::<ChaCha>::new(Tls13, &[1; 32], [0; 12], 0).unwrap();
        let mut packet = Vec::new();
        let _ = alert::protected(&mut packet, &mut tx, 50, ccs, invalid("test"));
        let wire = if ccs {
            assert!(packet.starts_with(wire::CCS));
            &mut packet[wire::CCS.len()..]
        } else {
            &mut packet[..]
        };
        let (kind, body) = rx.open(wire).unwrap();
        assert_eq!(kind, 21);
        assert_eq!(body, [2, 50]);
    }
}

fn update_stream(io: &mut Pausing) -> (Stream<&mut Pausing>, Application<Sha256>) {
    let keys = || {
        Transcript::<Sha256>::default()
            .handshake(&[7; 32], None)
            .test_application()
    };
    let mut wire = Wire::new(io);
    wire.select_tls13();
    let s = Stream::new(
        wire,
        stream::Channel::ChaCha(stream::Traffic::new(keys()).unwrap()),
        &Client::new("localhost", &[], &[], false),
        stream::Negotiated {
            suite: 0x1303,
            group: hello::X25519,
            resumed: false,
            retried: false,
            alpn: None,
            tickets: None,
        },
    );
    (s, keys())
}

#[test]
fn fragmented_key_update_and_short_writes_preserve_both_epochs() {
    // Split inside the notification, between records and inside the data.
    for allowance in [0, 3, 26, 27, 28, 48] {
        let mut io = Pausing {
            allowance,
            ..Default::default()
        };
        let (mut s, peer) = update_stream(&mut io);
        let mut old = sender::<_, ChaCha, 32>(&peer.server).unwrap();
        let mut buf = [0; 64];
        for part in [&[24, 0][..], &[0, 1, 1]] {
            let frame = old.seal(22, part, &mut buf).unwrap();
            s.transport_mut().input.extend(frame.iter());
            assert_eq!(s.read(&mut [0]).unwrap_err().kind(), ErrorKind::WouldBlock);
        }
        let mut next = sender::<_, ChaCha, 32>(&peer.server.next_secret()).unwrap();
        s.transport_mut()
            .input
            .extend(next.seal(23, b"y", &mut buf).unwrap().iter());
        let mut byte = [0];
        s.read_exact(&mut byte).unwrap();
        assert_eq!(&byte, b"y");
        s.flush().unwrap();
        assert!(s.transport_mut().output.is_empty());
        assert_eq!(s.write(b"x").unwrap(), 1);
        assert_eq!(s.flush().unwrap_err().kind(), ErrorKind::WouldBlock);
        s.transport_mut().allowance = usize::MAX;
        s.flush().unwrap();
        s.write_all(b"z").unwrap();
        drop(s);
        let (reply, rest) = io.output.split_at_mut(27);
        let mut rx = receiver::<_, ChaCha, 32>(&peer.client).unwrap();
        let (kind, body) = rx.open(reply).unwrap();
        assert_eq!(kind, 22);
        assert_eq!(body, [24, 0, 0, 1, 0]);
        let mut rx = receiver::<_, ChaCha, 32>(&peer.client.next_secret()).unwrap();
        let (first, second) = rest.split_at_mut(23);
        assert_eq!(rx.open(first).unwrap(), (23, &b"x"[..]));
        assert_eq!(rx.open(second).unwrap(), (23, &b"z"[..]));
    }
}

#[test]
fn queued_update_counts_against_the_write_budget() {
    let mut io = Pausing {
        allowance: 27,
        ..Default::default()
    };
    let (mut s, peer) = update_stream(&mut io);
    let mut old = sender::<_, ChaCha, 32>(&peer.server).unwrap();
    let mut buf = [0; 64];
    let update = old.seal(22, &[24, 0, 0, 1, 1], &mut buf).unwrap();
    s.transport_mut().input.extend(update.iter());
    assert_eq!(s.read(&mut [0]).unwrap_err().kind(), ErrorKind::WouldBlock);
    let data = vec![7; 65536];
    let n = s.write(&data).unwrap();
    assert_eq!(n, 65536 - 27);
    assert_eq!(s.transport_mut().output.len(), 27);
    s.transport_mut().allowance = usize::MAX;
    s.write_all(&data[n..]).unwrap();
    s.flush().unwrap();
    drop(s);
    let (reply, mut rest) = io.output.split_at_mut(27);
    let mut rx = receiver::<_, ChaCha, 32>(&peer.client).unwrap();
    assert_eq!(rx.open(reply).unwrap(), (22, &[24, 0, 0, 1, 0][..]));
    let mut rx = receiver::<_, ChaCha, 32>(&peer.client.next_secret()).unwrap();
    for piece in data[..n].chunks(16384).chain([&data[n..]]) {
        let (record, tail) = rest.split_at_mut(piece.len() + 22);
        assert_eq!(rx.open(record).unwrap(), (23, piece));
        rest = tail;
    }
    assert!(rest.is_empty());
}

#[test]
fn one_way_update_changes_only_the_read_key() {
    let mut io = Pausing {
        allowance: usize::MAX,
        ..Default::default()
    };
    let (mut s, peer) = update_stream(&mut io);
    let mut tx = sender::<_, ChaCha, 32>(&peer.server).unwrap();
    let mut buf = [0; 64];
    s.transport_mut()
        .input
        .extend(tx.seal(22, &[24, 0, 0, 1, 0], &mut buf).unwrap().iter());
    let mut tx = sender::<_, ChaCha, 32>(&peer.server.next_secret()).unwrap();
    s.transport_mut()
        .input
        .extend(tx.seal(23, b"y", &mut buf).unwrap().iter());
    let mut byte = [0];
    s.read_exact(&mut byte).unwrap();
    assert_eq!(&byte, b"y");
    s.write_all(b"z").unwrap();
    let mut rx = receiver::<_, ChaCha, 32>(&peer.client).unwrap();
    assert_eq!(
        rx.open(&mut s.transport_mut().output).unwrap(),
        (23, &b"z"[..])
    );
}

#[test]
fn pending_key_update_precedes_the_encrypted_fatal_alert() {
    let mut io = Pausing {
        allowance: usize::MAX,
        ..Default::default()
    };
    let (mut s, peer) = update_stream(&mut io);
    let mut tx = sender::<_, ChaCha, 32>(&peer.server).unwrap();
    let mut buf = [0; 64];
    s.transport_mut()
        .input
        .extend(tx.seal(22, &[24, 0, 0, 1, 1], &mut buf).unwrap().iter());
    let mut tx = sender::<_, ChaCha, 32>(&peer.server.next_secret()).unwrap();
    s.transport_mut()
        .input
        .extend(tx.seal(22, &[24, 0, 0, 1, 2], &mut buf).unwrap().iter());
    assert_eq!(s.read(&mut [0]).unwrap_err().kind(), ErrorKind::InvalidData);
    assert!(s.write(b"more").is_err());
    let (reply, alert) = s.transport_mut().output.split_at_mut(27);
    let mut rx = receiver::<_, ChaCha, 32>(&peer.client).unwrap();
    assert_eq!(rx.open(reply).unwrap(), (22, &[24, 0, 0, 1, 0][..]));
    let mut rx = receiver::<_, ChaCha, 32>(&peer.client.next_secret()).unwrap();
    assert_eq!(rx.open(alert).unwrap(), (21, &[2, 47][..]));
}

#[test]
fn invalid_header_fields_fail_without_waiting_for_more_input() {
    for data in [
        &[0xff][..],
        &[22, 2, 1],
        &[22, 3, 3, 72, 0],
        &[20, 3, 3, 0, 0],
    ] {
        let mut io = Pausing::default();
        let mut wire = Wire::new(&mut io);
        let mut msg = vec![];
        let (last, prefix) = data.split_last().unwrap();
        for byte in prefix {
            wire.io.input.push_back(*byte);
            assert_eq!(
                wire.message(None, &mut msg, true).unwrap_err().kind(),
                ErrorKind::WouldBlock
            );
        }
        wire.io.input.push_back(*last);
        let err = wire.message(None, &mut msg, true).unwrap_err();
        assert_eq!(err.kind(), ErrorKind::InvalidData);
        assert_eq!(alert::reply(&err), Some(50));
        assert_eq!(wire.buf.len(), 4096);
        assert_eq!(msg.capacity(), 0);
    }
}

#[test]
fn damaged_record_stops_delivery_and_sends_one_authenticated_alert() {
    use super::super::record::Version::Tls12;
    let mut tx = Sender::<ChaCha>::new(Tls12, &[2; 32], [0; 12], 0).unwrap();
    let mut packet = [0; 64];
    let mut io = Pausing {
        allowance: usize::MAX,
        ..Default::default()
    };
    let frame = tx.seal(23, b"secret", &mut packet).unwrap();
    *frame.last_mut().unwrap() ^= 1;
    io.input.extend(frame.iter());
    io.input
        .extend(tx.seal(23, b"suffix", &mut packet).unwrap().iter());
    let mut s = paused(&mut io);
    let mut out = [0xa5; 32];
    let err = s.read(&mut out).unwrap_err();
    assert_eq!(err.kind(), ErrorKind::InvalidData);
    assert_eq!(err.to_string(), "cannot decrypt peer's message");
    assert!(s.read(&mut out).is_err());
    assert!(s.write(b"more").is_err());
    assert_eq!(out, [0xa5; 32]);
    let mut rx = Receiver::<ChaCha>::new(Tls12, &[1; 32], [0; 12], 0).unwrap();
    assert_eq!(
        rx.open(&mut s.transport_mut().output).unwrap(),
        (21, &[2, 20][..])
    );
}

fn cache_ticket(cache: &mut Cache, id: &[u8], lifetime: u32, issued: u64) {
    let h = Transcript::<Sha256>::default().handshake(&[7; 32], None);
    let parsed = parse::NewTicket {
        lifetime,
        add: u32::MAX - 9,
        nonce: &[],
        id,
    };
    cache.insert(parsed, Psk::Short(h.client), issued, 0x1301);
}

#[test]
fn late_ticket_merges_with_newer_session_after_eviction() {
    let store = Arc::new(sessions::Hosts::default());
    let first = store.save("first.test", |c| {
        cache_ticket(c, b"expired entry", 60, 1);
        c.hint = Some(hello::X25519);
    });
    for n in 0..32 {
        store.save(&format!("h{n}.test"), |_| {});
    }
    let current = store.save("FIRST.test", |c| {
        assert!(c.hint.is_none() && c.tickets.is_empty());
        c.hint = Some(hello::P256);
        cache_ticket(c, b"current", 60, 2);
    });
    assert!(!Arc::ptr_eq(&first, &current));
    first.ticket(|c| cache_ticket(c, b"late", 60, 3));
    let entry = store.save("first.test", |c| {
        assert_eq!(c.hint, Some(hello::P256));
        assert_eq!(c.tickets.len(), 2);
        assert_eq!(c.tickets[0].identity.bytes(), b"current");
        assert_eq!(c.tickets[1].identity.bytes(), b"late");
    });
    assert!(Arc::ptr_eq(&current, &entry));
}

#[test]
fn expired_ticket_and_interrupted_connect_preserve_hint_but_refresh_keys() {
    let client = Client::new("localhost", &[], &[], true);
    let cache = client.cache.as_ref().unwrap();
    cache.save(client.host, |cache| {
        cache.hint = Some(hello::X25519);
        cache_ticket(cache, &[42; 32], 1, 0);
    });
    let attempt = || {
        let mut io = Pausing {
            allowance: usize::MAX,
            ..Default::default()
        };
        let err = client.connect(&mut io).err().unwrap();
        assert_eq!(err.kind(), ErrorKind::WouldBlock);
        cache.lookup(client.host, |cache| {
            assert!(cache.tickets.is_empty());
            assert_eq!(cache.hint, Some(hello::X25519));
        });
        // key_share extension containing exactly one 32-byte X25519 share.
        let header = [0, 51, 0, 38, 0, 36, 0, 29, 0, 32];
        let key = io
            .output
            .windows(header.len() + 32)
            .find(|w| w.starts_with(&header))
            .unwrap();
        <[u8; 32]>::try_from(&key[header.len()..]).unwrap()
    };
    assert_ne!(attempt(), attempt());
}

#[test]
fn ticket_cache_reuses_only_equal_size_opaque_identities() {
    let mut cache = Cache::default();
    for i in 0..8 {
        cache_ticket(&mut cache, &[i; 256], 60, 7);
    }
    let slot = cache.tickets[0].identity.bytes().as_ptr();
    cache_ticket(&mut cache, &[8; 256], 60, 8);
    assert_eq!(cache.tickets.len(), 8);
    assert_eq!(cache.tickets[7].identity.bytes().as_ptr(), slot);
    assert_eq!(cache.tickets[7].identity.bytes(), [8; 256]);
    cache_ticket(&mut cache, &[9; 33], 60, 9);
    assert_eq!(cache.tickets[7].identity.bytes(), [9; 33]);
    cache_ticket(&mut cache, &[10; 32], 60, 10);
    assert!(matches!(
        cache.tickets[7].identity,
        Identity::Inline { len: 32, .. }
    ));
    for i in (3..=10).rev() {
        let t = cache.tickets.pop_back().unwrap();
        assert_eq!(t.identity.bytes()[0], i);
    }
    assert!(cache.tickets.is_empty());
}

#[test]
fn ticket_expiry_and_age_follow_the_pinned_client() {
    let mut data = [0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1, 1, 0, 0];
    for (wire, ttl) in [
        (0u32, 0),
        (1, 1),
        (604800, 604800),
        (604801, 604800),
        (u32::MAX, 604800),
    ] {
        data[..4].copy_from_slice(&wire.to_be_bytes());
        let parsed = parse::ticket(&data).unwrap();
        assert_eq!(parsed.lifetime, ttl);
        let mut cache = Cache::default();
        cache_ticket(&mut cache, parsed.id, parsed.lifetime, 10);
        let t = cache.tickets.pop_back().unwrap();
        assert!(t.valid(10 + u64::from(ttl)));
        assert_eq!(t.valid(11 + u64::from(ttl)), ttl == 0);
        assert_eq!(t.valid(604811), ttl == 0);
        assert_eq!(t.valid(u64::MAX), ttl == 0);
        if ttl == 0 {
            for at in [10 + 4_294_968, u64::MAX] {
                let Resume::Tls13 { age, .. } = t.offer(at) else {
                    panic!()
                };
                assert_eq!(age, u32::MAX - 10);
            }
        }
        for (now, expected) in [(9, u32::MAX - 9), (10, u32::MAX - 9), (11, 990)] {
            let Resume::Tls13 { age, ticket, .. } = t.offer(now) else {
                panic!()
            };
            assert_eq!(age, expected);
            assert_eq!(ticket, [1]);
        }
    }
}

#[test]
fn clock_failure_consumes_only_the_selected_ticket() {
    use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};
    let calls = Arc::new(AtomicUsize::new(0));
    let clock = calls.clone();
    let config = Connector::builder()
        .time_provider(move || {
            let n = clock.fetch_add(1, Relaxed);
            (n != 0).then_some(100)
        })
        .build();
    let client = config.client("localhost");
    assert!(client.prepare().unwrap().ticket.is_none());
    assert_eq!(calls.load(Relaxed), 0);
    client.cache.as_ref().unwrap().save(client.host, |cache| {
        cache_ticket(cache, b"older", 60, 80);
        cache_ticket(cache, b"newer", 60, 90);
    });
    assert!(client.prepare().unwrap().ticket.is_none());
    let offer = client.prepare().unwrap();
    assert_eq!(offer.at, 100);
    assert_eq!(offer.ticket.unwrap().identity.bytes(), b"older");
    assert!(client.prepare().unwrap().ticket.is_none());
    assert_eq!(calls.load(Relaxed), 2);
}

// Match the reference tool's fixed-clock cases without changing system time.
#[test]
fn ticket_offer_at_the_reference_clock_boundaries() {
    for (wire, elapsed, expected) in [
        (0u32, 604_801u64, Some(604_801_007u32)),
        (0, 4_294_968, Some(6)),
        (60, 60, Some(60_007)),
        (60, 61, None),
        (u32::MAX, 604_800, Some(604_800_007)),
        (u32::MAX, 604_801, None),
    ] {
        let mut data = [0, 0, 0, 0, 0, 0, 0, 7, 0, 0, 1, 1, 0, 0];
        data[..4].copy_from_slice(&wire.to_be_bytes());
        let parsed = parse::ticket(&data).unwrap();
        let mut cache = Cache::default();
        let hash = Transcript::<Sha256>::default().handshake(&[7; 32], None);
        cache.insert(parsed, Psk::Short(hash.client), 100, 0x1301);
        let t = cache.tickets.pop_back().unwrap();
        let at = 100 + elapsed;
        let actual = t.valid(at).then(|| {
            let Resume::Tls13 { age, .. } = t.offer(at) else {
                panic!()
            };
            age
        });
        assert_eq!(actual, expected, "lifetime={wire} elapsed={elapsed}");
    }
}

#[test]
fn ticket_extension_boundaries_and_errors() {
    let mut body = vec![0, 0, 0, 60, 0, 0, 0, 1, 255];
    body.extend(0..255);
    body.extend([0, 1, 42]);
    let offset = body.len();
    let mut list = Vec::new();
    for ty in [0u16, 63, 64, 127, 128, 255, 256, 65535] {
        list.extend(ty.to_be_bytes());
        list.extend([0, 0]);
    }
    body.extend((list.len() as u16).to_be_bytes());
    body.extend(&list);
    assert_eq!(parse::ticket(&body).unwrap().nonce.len(), 255);
    for duplicate in list.as_chunks::<4>().0 {
        body.truncate(offset + 2 + list.len());
        body[offset + 1] = (list.len() + 4) as u8;
        body.extend(duplicate);
        let e = parse::ticket(&body).err().unwrap();
        assert_eq!(alert::reply(&e), Some(47));
    }
    body.pop();
    let err = parse::ticket(&body).err().unwrap();
    assert_eq!(alert::reply(&err), Some(50));
}

#[test]
fn post_handshake_borrows_coalesced_messages_and_resumes_after_would_block() {
    let ticket = [4, 0, 0, 14, 0, 0, 0, 30, 0, 0, 0, 1, 0, 0, 1, 9, 0, 0];
    let wrong = [20, 0, 0, 12, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12];
    for at in 0..=wrong.len() {
        let mut io = Pausing {
            allowance: usize::MAX,
            ..Default::default()
        };
        let (mut stream, peer) = update_stream(&mut io);
        let mut tx = sender::<_, ChaCha, 32>(&peer.server).unwrap();
        let mut buf = [0; 96];
        let first = [&ticket[..], &wrong[..at]].concat();
        stream
            .transport_mut()
            .input
            .extend(tx.seal(22, &first, &mut buf).unwrap().iter());
        let mut out = [42];
        if at < wrong.len() {
            assert_eq!(
                stream.read(&mut out).unwrap_err().kind(),
                ErrorKind::WouldBlock
            );
            assert!(stream.transport().output.is_empty());
            stream
                .transport_mut()
                .input
                .extend(tx.seal(22, &wrong[at..], &mut buf).unwrap().iter());
        }
        let err = stream.read(&mut out).unwrap_err();
        assert_eq!(out, [42]);
        assert_eq!(err.kind(), ErrorKind::InvalidData);
        assert_eq!(
            err.to_string(),
            "received unexpected handshake message: got Finished when expecting NewSessionTicket or KeyUpdate"
        );
        let mut rx = receiver::<_, ChaCha, 32>(&peer.client).unwrap();
        let (kind, alert) = rx.open(&mut stream.transport_mut().output).unwrap();
        assert_eq!((kind, alert), (21, &[2, 10][..]));
    }
}

#[test]
fn post_handshake_rejects_bad_framing_before_type() {
    use super::super::record::Version::Tls12;
    let mut io = Pausing {
        allowance: usize::MAX,
        ..Default::default()
    };
    let mut stream = paused(&mut io);
    let mut tx = Sender::<ChaCha>::new(Tls12, &[2; 32], [0; 12], 0).unwrap();
    stream
        .transport_mut()
        .input
        .extend(tx.seal(22, &[11, 0, 0, 0], &mut [0; 64]).unwrap().iter());
    let err = stream.read(&mut [0]).unwrap_err();
    assert_eq!(
        err.to_string(),
        r#"received corrupt message of type MissingData("u24")"#
    );
    let mut rx = Receiver::<ChaCha>::new(Tls12, &[1; 32], [0; 12], 0).unwrap();
    let (kind, alert) = rx.open(&mut stream.transport_mut().output).unwrap();
    assert_eq!((kind, alert), (21, &[2, 50][..]));
}

#[test]
fn complete_post_handshake_messages_leave_scratch_unallocated() {
    let input = [22, 3, 3, 0, 9, 0, 0, 0, 0, 24, 0, 0, 1, 0];
    let mut wire = Wire::new(&input[..]);
    let mut scratch = Vec::new();
    wire.record(None, wire::Phase::Application).unwrap();
    for expected in [&input[5..9], &input[9..]] {
        assert_eq!(
            wire.next_message(None, &mut scratch, false).unwrap(),
            expected
        );
        assert_eq!(scratch.capacity(), 0);
    }
    wire.aligned().unwrap();
}

#[test]
fn handshake_order_reports_only_the_remaining_alternatives() {
    use parse::Expected::*;
    let msg = [4, 0, 0, 6, 0, 0, 0, 30, 0, 0];
    for (state, names) in [
        (
            ServerHello { allow_retry: true },
            "ServerHello or HelloRetryRequest",
        ),
        (ServerHello { allow_retry: false }, "ServerHello"),
        (
            ServerKeyExchange { allow_status: true },
            "ServerKeyExchange or CertificateStatus",
        ),
        (
            ServerKeyExchange {
                allow_status: false,
            },
            "ServerKeyExchange",
        ),
        (ServerHelloDone, "ServerHelloDone"),
        (Finished, "Finished"),
    ] {
        let err = state.body(&msg, true).unwrap_err();
        assert_eq!(
            err.to_string(),
            format!(
                "received unexpected handshake message: got NewSessionTicket when expecting {names}"
            )
        );
        assert_eq!(alert::reply(&err), Some(10));
    }
    for (allow_request, names) in [
        (true, "Certificate or CertificateRequest"),
        (false, "Certificate"),
    ] {
        let err = Certificate { allow_request }
            .body(&[20, 0, 0, 0], false)
            .unwrap_err();
        assert_eq!(
            err.to_string(),
            format!("received unexpected handshake message: got Finished when expecting {names}")
        );
        assert_eq!(alert::reply(&err), Some(10));
    }
}

#[test]
fn unexpected_tickets_are_decoded_with_the_current_version() {
    use parse::Expected::Finished;
    for (data, tls12, reason) in [
        (
            &[4, 0, 0, 6, 0, 0, 0, 30, 0, 0][..],
            false,
            r#"MissingData("u32")"#,
        ),
        (
            &[4, 0, 0, 14, 0, 0, 0, 30, 0, 0, 0, 1, 0, 0, 1, 9, 0, 0],
            true,
            r#"TrailingData("HandshakeMessagePayload")"#,
        ),
        (&[11, 0, 0, 3, 0, 0, 0], false, r#"MissingData("u24")"#),
    ] {
        let err = Finished.body(data, tls12).unwrap_err();
        assert_eq!(alert::reply(&err), Some(50));
        assert!(err.to_string().ends_with(reason));
    }
}

#[test]
fn misplaced_client_hello_checks_nested_fields_before_message_order() {
    use parse::Expected::Finished;
    let check = |tail: &[u8], code, suffix: &str| {
        let mut msg = vec![1, 0, 0, 0, 3, 3];
        msg.extend([0; 33]); // random and an empty session ID
        msg.extend(tail);
        msg[3] = (msg.len() - 4).try_into().unwrap();
        for tls12 in [true, false] {
            let err = Finished.body(&msg, tls12).unwrap_err();
            assert_eq!(alert::reply(&err), Some(code), "{err}");
            assert!(err.to_string().ends_with(suffix), "{err}");
        }
    };
    check(&[0, 0], 50, r#"IllegalEmptyList("CipherSuites")"#);
    check(&[0, 1, 1], 50, r#"MissingData("CipherSuite")"#);
    check(&[0, 2, 0, 1, 0], 50, r#"IllegalEmptyList("Compressions")"#);
    let fields = [0, 2, 0x13, 1, 1, 0];
    let wrong = "got ClientHello when expecting Finished";
    check(&fields, 10, wrong);
    let extensions = |list: &[u8], code, suffix: &str| {
        let mut tail = fields.to_vec();
        tail.extend((list.len() as u16).to_be_bytes());
        tail.extend(list);
        check(&tail, code, suffix);
    };
    extensions(&[], 10, wrong);
    extensions(&[0, 16, 0, 3, 0, 1, 0], 50, "IllegalEmptyValue");
    extensions(&[0, 51, 0, 3, 0, 1, 0], 50, r#"MissingData("NamedGroup")"#);
    extensions(&[0, 23, 0, 0, 0, 23, 0, 1, 5], 47, "DuplicateExtension(23)");
    extensions(
        &[0, 41, 0, 2, 0, 0, 0],
        50,
        r#"IllegalEmptyList("PskIdentities")"#,
    );
    let mut psk = vec![0, 41, 0, 13, 0, 7, 0, 1, 1, 0, 0, 0, 0, 0, 2, 1, 1];
    extensions(&psk, 10, wrong);
    psk.push(0);
    extensions(&psk, 47, "PreSharedKeyIsNotFinalExtension");
}

#[test]
fn echoed_resumption_offer_with_large_cookie_is_well_formed_but_unexpected() {
    let protocols = hello::Protocols::new(&[b"h2", b"http/1.1"]).unwrap();
    let mut buffer = vec![0; 20_000];
    for seed in [0, 0x1234, u16::MAX] {
        let offer = hello::ClientHello {
            suites: &hello::Suites::DEFAULT,
            random: &[7; 32],
            session: &[42; 32],
            seed,
            dns: Some("example.test"),
            alpn: &protocols,
            shares: &[hello::Share {
                group: hello::X25519,
                key: &[8; 32],
            }],
            resume: hello::Resume::Tls13 {
                ticket: b"ticket",
                age: 7,
                suite: 0x1302,
                binder: &[0; 48],
            },
            retry: Some(hello::Retry {
                suite: 0x1302,
                group: None,
                cookie: Some(&[9; 16_384]),
            }),
        };
        let msg = offer.encode_resuming(&mut buffer, |_| [1; 48]).unwrap();
        let err = parse::Expected::ServerHello { allow_retry: false }
            .body(msg, false)
            .unwrap_err();
        assert_eq!(alert::reply(&err), Some(10), "{err}");
        assert!(
            err.to_string()
                .ends_with("got ClientHello when expecting ServerHello")
        );
    }
}

#[test]
fn handshake_budget_survives_paused_reads_and_resets_after_consumption() {
    // Four record headers leave 65,515 bytes for handshake messages.
    // The first four bytes are another message sharing the first record.
    let mut scratch = Vec::new();
    let mut wire = Wire::new(Pausing::default());
    for extra in [0, 0, 1] {
        let n = 65507 + extra;
        let mut data = vec![14, 0, 0, 0, 20, 0, (n >> 8) as u8, n as u8];
        data.resize(8 + n, 9);
        let mut input = Vec::new();
        for part in data.chunks(16384) {
            input.extend([22, 3, 3]);
            input.extend((part.len() as u16).to_be_bytes());
            input.extend(part);
        }
        let split = 65534;
        wire.io.input.extend(&input[..split]);
        wire.message(None, &mut scratch, true).unwrap();
        assert_eq!(scratch, [14, 0, 0, 0]);
        scratch.clear();
        let err = wire.next_message(None, &mut scratch, true).unwrap_err();
        assert_eq!(err.kind(), ErrorKind::WouldBlock);
        wire.io.input.extend(&input[split..]);
        let result = wire.next_message(None, &mut scratch, true);
        if extra == 0 {
            assert_eq!(result.unwrap(), &data[4..]);
            wire.aligned().unwrap();
        } else {
            let err = result.unwrap_err();
            assert_eq!(err.to_string(), "message buffer full");
            assert_eq!(alert::reply(&err), None);
            assert_eq!(wire.io.input.len(), 1);
        }
    }
}

#[test]
fn oversized_header_in_same_record_precedes_decoding_but_next_record_does_not() {
    let bad = [11, 1, 0, 0];
    for prefix in [0, 1, 2, 3, 4] {
        let mut data = vec![22, 3, 3, 0, 8 + prefix, 14, 0, 0, 0, 14, 0, 0, 0];
        data.extend(&bad[..usize::from(prefix)]);
        if prefix < 4 {
            data.extend([22, 3, 3, 0, 4 - prefix]);
            data.extend(&bad[usize::from(prefix)..]);
        }
        let mut wire = Wire::new(&data[..]);
        let mut scratch = Vec::new();
        if prefix < 4 {
            for _ in 0..2 {
                wire.message(None, &mut scratch, true).unwrap();
                assert_eq!(scratch, [14, 0, 0, 0]);
            }
        }
        let err = wire.message(None, &mut scratch, true).unwrap_err();
        assert_eq!(
            err.to_string(),
            "received corrupt message of type HandshakePayloadTooLarge"
        );
        assert_eq!(alert::reply(&err), None);
        assert!(scratch.capacity() < 32);
    }
}

#[test]
fn large_handshake_transfers_storage_and_preserves_both_tails() {
    fn record(data: &[u8], input: &mut Vec<u8>) {
        input.extend([22, 3, 3]);
        input.extend((data.len() as u16).to_be_bytes());
        input.extend(data);
    }
    let body = 62_000u16;
    let mut msg = vec![11, 0];
    msg.extend(body.to_be_bytes());
    msg.extend((0..body).map(|i| i as u8));
    let done = [14, 0, 0, 0];
    let next = [20, 0, 0, 1, 7];
    for split in 0..=4 {
        let mut input = Vec::new();
        // Start at a nonzero offset in the receive buffer.
        record(&done, &mut input);
        if split != 0 {
            record(&msg[..split], &mut input);
        }
        let mut remaining = &msg[split..];
        while remaining.len() > 16_000 {
            record(&remaining[..16_000], &mut input);
            remaining = &remaining[16_000..];
        }
        record(&[remaining, &done].concat(), &mut input);
        record(&next, &mut input);
        let mut wire = Wire::new(&input[..]);
        let mut scratch = Vec::new();
        wire.message(None, &mut scratch, true).unwrap();
        assert_eq!(scratch, done);
        wire.message(None, &mut scratch, true).unwrap();
        assert_eq!(scratch, msg);
        assert!(wire.buf.capacity() <= 4096);
        assert_eq!(&wire.buf[wire.pending.clone()], &done);
        assert!(wire.io.is_empty());
        wire.message(None, &mut scratch, true).unwrap();
        assert_eq!(scratch, done);
        wire.message(None, &mut scratch, true).unwrap();
        assert_eq!(scratch, next);
        wire.aligned().unwrap();
    }
}

#[test]
fn large_ticket_does_not_overwrite_earlier_plaintext() {
    let mut io = Pausing::default();
    let (mut s, peer) = update_stream(&mut io);
    let mut tx = sender::<_, ChaCha, 32>(&peer.server).unwrap();
    let mut packet = vec![0; wire::MAX + 32];
    let len = 64_000u16;
    let mut msg = vec![4, 0];
    msg.extend((len + 13).to_be_bytes());
    msg.extend([0, 0, 0, 30, 0, 0, 0, 1, 0]);
    msg.extend(len.to_be_bytes());
    msg.resize(msg.len() + usize::from(len), 9);
    msg.extend([0, 0]);
    s.transport_mut()
        .input
        .extend(tx.seal(23, b"first", &mut packet).unwrap().iter());
    s.transport_mut()
        .input
        .extend(tx.seal(22, &msg[..100], &mut packet).unwrap().iter());
    let mut data = [0; 5];
    assert_eq!(s.read(&mut data[..1]).unwrap(), 1);
    s.read_exact(&mut data[1..]).unwrap();
    assert_eq!(&data, b"first");
    for part in msg[100..].chunks(wire::MAX) {
        s.transport_mut()
            .input
            .extend(tx.seal(22, part, &mut packet).unwrap().iter());
    }
    s.transport_mut()
        .input
        .extend(tx.seal(23, b"after", &mut packet).unwrap().iter());
    s.read_exact(&mut data).unwrap();
    assert_eq!(&data, b"after");
}

#[test]
fn paused_large_ticket_keeps_the_following_key_update_and_new_epoch_record() {
    let mut io = Pausing::default();
    let (mut stream, peer) = update_stream(&mut io);
    let mut tx = sender::<_, ChaCha, 32>(&peer.server).unwrap();
    let mut next = sender::<_, ChaCha, 32>(&peer.server.next_secret()).unwrap();
    let mut packet = vec![0; wire::MAX + 32];
    let len = 64_000u16;
    let mut msg = vec![4, 0];
    msg.extend((len + 13).to_be_bytes());
    msg.extend([0, 0, 0, 30, 0, 0, 0, 1, 0]);
    msg.extend(len.to_be_bytes());
    msg.resize(msg.len() + usize::from(len), 9);
    msg.extend([0, 0]);
    let mut chunks = msg.chunks(16_384).peekable();
    while let Some(chunk) = chunks.next() {
        if chunks.peek().is_none() {
            let tail = [chunk, &[24, 0, 0, 1, 0]].concat();
            stream
                .transport_mut()
                .input
                .extend(tx.seal(22, &tail, &mut packet).unwrap().iter());
            break;
        }
        let frame = tx.seal(22, chunk, &mut packet).unwrap();
        for part in [&frame[..2], &frame[2..512], &frame[512..]] {
            stream.transport_mut().input.extend(part);
            assert_eq!(
                stream.read(&mut [0]).unwrap_err().kind(),
                ErrorKind::WouldBlock
            );
        }
    }
    stream
        .transport_mut()
        .input
        .extend(next.seal(23, b"ok", &mut packet).unwrap().iter());
    let mut echo = [0; 2];
    stream.read_exact(&mut echo).unwrap();
    assert_eq!(&echo, b"ok");
}

#[test]
fn streamed_cleartext_survives_pauses_in_the_header_body_and_coalesced_suffix() {
    let n = 62_000u16;
    let mut msg = vec![11, 0];
    msg.extend(n.to_be_bytes());
    msg.extend((0..n).map(|i| (i % 251) as u8));
    for malformed in [false, true] {
        let suffix = if malformed {
            [20, 1, 0, 0, 0]
        } else {
            [20, 0, 0, 1, 7]
        };
        let mut bytes = Vec::new();
        for part in [&msg[..], &suffix].concat().chunks(wire::MAX) {
            bytes.extend([22, 3, 3]);
            bytes.extend((part.len() as u16).to_be_bytes());
            bytes.extend(part);
        }
        let mut wire = Wire::new(Pausing::default());
        let mut scratch = Vec::new();
        let mut previous = 0;
        for end in [
            2,
            5,
            8,
            9,
            65,
            4096,
            8191,
            16389,
            16390,
            bytes.len() - 5,
            bytes.len() - 2,
        ] {
            wire.io.input.extend(&bytes[previous..end]);
            previous = end;
            let err = wire.next_message(None, &mut scratch, true).unwrap_err();
            assert_eq!(err.kind(), ErrorKind::WouldBlock, "at {end}: {err}");
            assert_eq!(wire.buf.capacity(), 4096);
        }
        wire.io.input.extend(&bytes[previous..]);
        let result = wire.next_message(None, &mut scratch, true);
        if malformed {
            assert!(
                result
                    .unwrap_err()
                    .to_string()
                    .ends_with("HandshakePayloadTooLarge")
            );
        } else {
            assert_eq!(result.unwrap(), msg);
            scratch.clear();
            assert_eq!(wire.next_message(None, &mut scratch, true).unwrap(), suffix);
            wire.aligned().unwrap();
        }
    }
}

#[test]
fn oversized_lookahead_waits_for_the_entire_record() {
    for size in [5u16, 4092, 16384, 18431] {
        let [hi, lo] = size.to_be_bytes();
        let header = [22, 3, 3, hi, lo, 20, 1, 0, 0];
        let mut msg = vec![];
        let mut partial = Wire::new(&header[..]);
        let eof = partial.message(None, &mut msg, true).unwrap_err();
        assert_eq!(eof.kind(), ErrorKind::UnexpectedEof);
        assert!(alert::reply(&eof).is_none());
        let mut wire = Wire::new(Pausing::default());
        wire.io.input.extend(header);
        let wait = wire.next_message(None, &mut msg, true).unwrap_err();
        assert_eq!(wait.kind(), ErrorKind::WouldBlock);
        assert_eq!(msg.capacity(), 0);
        wire.io.input.resize(usize::from(size) - 4, 7);
        let err = wire.next_message(None, &mut msg, true).unwrap_err();
        assert_eq!(err.kind(), ErrorKind::InvalidData);
        assert_eq!(
            err.to_string(),
            "received corrupt message of type HandshakePayloadTooLarge"
        );
        assert!(alert::reply(&err).is_none());
        assert_eq!(msg.capacity(), 0);
    }
}

#[test]
fn zero_writes_during_a_fragmented_hello_keep_the_framed_offset() {
    struct Sink {
        bytes: Vec<u8>,
        limit: usize,
        zeros: usize,
        flushes: usize,
    }
    impl Write for Sink {
        fn write(&mut self, data: &[u8]) -> Result<usize> {
            if self.bytes.len() == self.limit && self.zeros > 0 {
                self.zeros -= 1;
                return Ok(0);
            }
            let n = if self.bytes.len() < self.limit {
                (self.limit - self.bytes.len()).min(data.len())
            } else {
                data.len()
            };
            self.bytes.extend_from_slice(&data[..n]);
            Ok(n)
        }
        fn flush(&mut self) -> Result<()> {
            self.flushes += 1;
            Ok(())
        }
    }
    let payload: Vec<u8> = (0..wire::MAX * 2 + 57).map(|i| i as u8).collect();
    let mut framed = Vec::new();
    wire::HandshakeWrite::default()
        .send(
            &mut framed,
            &payload,
            true,
            false,
            &mut wire::HandshakeIo::Prior,
        )
        .unwrap();
    // Includes the compatibility CCS, split headers, and record boundaries.
    for limit in [0, 3, 6, 9, 11, 12, 16395, 16396, 32784, framed.len() - 1] {
        let mut io = Sink {
            bytes: Vec::new(),
            limit,
            zeros: 3,
            flushes: 0,
        };
        let mut output = wire::HandshakeWrite::default();
        for mut mode in [wire::HandshakeIo::Prior, wire::HandshakeIo::Buffered] {
            let err = output
                .send(&mut io, &payload, true, false, &mut mode)
                .unwrap_err();
            assert_eq!(err.kind(), ErrorKind::WriteZero);
            assert!(mode == wire::HandshakeIo::Yielded && !output.complete);
            assert_eq!(io.bytes, &framed[..limit]);
        }
        assert_eq!((io.zeros, io.flushes), (0, 3));
        output
            .send(
                &mut io,
                &payload,
                true,
                false,
                &mut wire::HandshakeIo::Prior,
            )
            .unwrap();
        assert!(output.complete);
        assert_eq!(io.bytes, framed);
        assert_eq!(io.flushes, 4);
    }
}

#[test]
fn client_hello_zero_and_failed_flush_leave_the_original_bytes_pending() {
    #[derive(Default)]
    struct Socket {
        bytes: Vec<u8>,
        writes: usize,
        flushes: usize,
    }
    impl Write for Socket {
        fn write(&mut self, data: &[u8]) -> Result<usize> {
            self.writes += 1;
            if self.writes == 1 {
                self.bytes.extend_from_slice(data);
            }
            assert_eq!(self.bytes, data);
            match self.writes {
                1..=3 => Ok(0),
                4 => Err(ErrorKind::Interrupted.into()),
                5 => Ok(data.len()),
                _ => panic!("sent ClientHello twice"),
            }
        }
        fn flush(&mut self) -> Result<()> {
            self.flushes += 1;
            if self.flushes == 1 {
                return Err(ErrorKind::BrokenPipe.into());
            }
            Ok(())
        }
    }
    impl Read for Socket {
        fn read(&mut self, _: &mut [u8]) -> Result<usize> {
            assert_eq!(
                self.flushes, 4,
                "explicit drain must finish before the first read"
            );
            Err(ErrorKind::WouldBlock.into())
        }
    }
    let mut s = Arc::new(Connector::default())
        .open("localhost", Socket::default())
        .unwrap();
    assert_eq!(s.flush().unwrap_err().kind(), ErrorKind::BrokenPipe);
    s.flush().unwrap();
    assert_eq!(s.transport().writes, 5);
    assert_eq!(s.read(&mut [0]).unwrap_err().kind(), ErrorKind::WouldBlock);
}

#[test]
fn interrupted_client_hello_reuses_framing_and_never_resends_after_flush_failure() {
    struct Sink {
        bytes: Vec<u8>,
        limit: usize,
        flushes: u8,
    }
    impl Write for Sink {
        fn write(&mut self, data: &[u8]) -> Result<usize> {
            let n = data.len().min(self.limit - self.bytes.len());
            if n == 0 {
                return Err(io::ErrorKind::TimedOut.into());
            }
            self.bytes.extend_from_slice(&data[..n]);
            Ok(n)
        }
        fn flush(&mut self) -> Result<()> {
            self.flushes += 1;
            Err(io::ErrorKind::WouldBlock.into())
        }
    }
    let payload: Vec<u8> = (0..wire::MAX * 2 + 57).map(|i| i as u8).collect();
    for retry in [false, true] {
        let mut expected = Vec::new();
        if retry {
            expected.extend_from_slice(wire::CCS);
        }
        for chunk in payload.chunks(wire::MAX) {
            expected.extend([22, 3, if retry { 3 } else { 1 }]);
            expected.extend((chunk.len() as u16).to_be_bytes());
            expected.extend(chunk);
        }
        let mut sink = Sink {
            bytes: Vec::new(),
            limit: 0,
            flushes: 0,
        };
        let mut output = wire::HandshakeWrite::default();
        for end in [
            0,
            3,
            5,
            6,
            8,
            11,
            12,
            16389,
            16394,
            16398,
            32786,
            expected.len() - 1,
        ] {
            sink.limit = end;
            assert_eq!(
                output
                    .send(
                        &mut sink,
                        &payload,
                        retry,
                        false,
                        &mut wire::HandshakeIo::Prior
                    )
                    .unwrap_err()
                    .kind(),
                io::ErrorKind::TimedOut
            );
            assert_eq!(sink.bytes, &expected[..end]);
        }
        sink.limit = expected.len();
        assert_eq!(
            output
                .send(
                    &mut sink,
                    &payload,
                    retry,
                    false,
                    &mut wire::HandshakeIo::Prior
                )
                .unwrap_err()
                .kind(),
            io::ErrorKind::WouldBlock
        );
        output
            .send(
                &mut sink,
                &payload,
                retry,
                false,
                &mut wire::HandshakeIo::Prior,
            )
            .unwrap();
        assert_eq!(sink.bytes, expected);
        assert_eq!(sink.flushes, 1);
    }
}
