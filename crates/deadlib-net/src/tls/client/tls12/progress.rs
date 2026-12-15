//! Blocking TLS 1.2 handshake after ServerHello. Keep the active state on
//! the stack until a transport pause requires it to outlive the call.
use super::*;
use handshake::Paused;

pub(in super::super) struct Saved {
    wire: Wire<()>,
    flight: Flight,
}

// Saved is already boxed on pause. Boxing individual suites would allocate twice.
#[allow(clippy::large_enum_variant)]
enum Flight {
    Aes128(Progress<Sha256, Aes<16>, 16>),
    Aes256(Progress<Sha384, Aes<32>, 32>),
    ChaCha(Progress<Sha256, ChaCha, 32>),
}

impl Saved {
    pub(in super::super) fn read_progress(&self) -> bool {
        self.wire.read_progress
    }

    pub(in super::super) fn resume<S: Read + Write>(
        self,
        transport: S,
        client: &Client<'_>,
        prepared: Prepared,
        pending: &mut Option<Prepared>,
    ) -> Result<Stream<S>> {
        let mut io = self.wire.with_io(transport);
        io.read_progress = false;
        io.input = wire::Input::Read;
        macro_rules! resume {
            ($state:ident,$variant:ident) => {
                $state.drive(
                    io,
                    client,
                    prepared,
                    pending,
                    false,
                    Flight::$variant,
                    Channel::$variant,
                )
            };
        }
        match self.flight {
            Flight::Aes128(state) => resume!(state, Aes128),
            Flight::Aes256(state) => resume!(state, Aes256),
            Flight::ChaCha(state) => resume!(state, ChaCha),
        }
    }

    #[cold]
    fn save(self, mut prepared: Prepared, pending: &mut Option<Prepared>) {
        match &mut prepared.paused {
            Some(Paused::Tls12(saved)) => **saved = Some(self),
            _ => prepared.paused = Some(Paused::Tls12(Box::new(Some(self)))),
        }
        *pending = Some(prepared);
    }
}

pub(in super::super) fn connect<S: Read + Write>(
    client: &Client<'_>,
    io: Wire<S>,
    params: Params,
    mut prepared: Prepared,
    pending: &mut Option<Prepared>,
    hello: (Vec<u8>, Vec<u8>),
    prior_write: bool,
) -> Result<Stream<S>> {
    macro_rules! negotiate {
        ($hash:ty,$cipher:ty,$n:literal,$variant:ident) => {{
            let state =
                Progress::<$hash, $cipher, $n>::new(params, prepared.session.take(), hello)?;
            state.drive(
                io,
                client,
                prepared,
                pending,
                prior_write,
                Flight::$variant,
                Channel::$variant,
            )
        }};
    }
    match params.suite {
        0xc02b | 0xc02f => negotiate!(Sha256, Aes<16>, 16, Aes128),
        0xc02c | 0xc030 => negotiate!(Sha384, Aes<32>, 32, Aes256),
        0xcca8 | 0xcca9 => negotiate!(Sha256, ChaCha, 32, ChaCha),
        _ => Err(invalid("unsupported TLS 1.2 suite")),
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Stage {
    Certificate,
    Exchange,
    Request,
    Done,
    SendFull,
    Ticket,
    ChangeCipher,
    Finished,
}

struct Keys<H: Hash, C: Cipher, const N: usize> {
    prf: Hmac<H>,
    traffic: Traffic<H, C, N>,
    group: u16,
    session: Option<Session>,
}

impl<H: Hash, C: Cipher, const N: usize> Keys<H, C, N> {
    fn new(session: Session, p: &Params) -> Result<Self> {
        let prf = Hmac::<H>::new(&session.master.0);
        let traffic = traffic(&prf, p)?;
        Ok(Self {
            prf,
            traffic,
            group: session.group,
            session: Some(session),
        })
    }
}

struct Progress<H: Hash, C: Cipher, const N: usize> {
    params: Params,
    transcript: Transcript<H>,
    stage: Stage,
    keys: Option<Keys<H, C, N>>,
    msg: Vec<u8>,
    proof: Vec<u8>,
    scratch: Vec<u8>,
    stapled: bool,
    requested: bool,
    renewal_len: usize,
    lifetime: u32,
    packet: [u8; 192],
    len: usize,
    output: wire::HandshakeWrite,
}

impl<H: Hash, C: Cipher, const N: usize> Progress<H, C, N> {
    fn new(
        params: Params,
        session: Option<Session>,
        (mut msg, mut proof): (Vec<u8>, Vec<u8>),
    ) -> Result<Self> {
        // Check the suite before EMS. Neither mismatch sends an alert.
        let (stage, keys) = if params.resumed {
            let old = session.ok_or_else(|| invalid("unexpected resumption"))?;
            if old.suite != params.suite {
                return Err(invalid(
                    "peer misbehaved: ResumptionOfferedWithVariedCipherSuite",
                ));
            }
            if old.ems != params.ems {
                return Err(invalid("peer misbehaved: ResumptionOfferedWithVariedEms"));
            }
            (Stage::Ticket, Some(Keys::new(old, &params)?))
        } else {
            (Stage::Certificate, None)
        };
        let mut transcript = Transcript::default();
        transcript.push(&msg);
        transcript.push(&proof);
        msg.clear();
        proof.clear();
        Ok(Self {
            params,
            transcript,
            stage,
            keys,
            msg,
            proof,
            scratch: Vec::new(),
            stapled: false,
            requested: false,
            renewal_len: 0,
            lifetime: 0,
            packet: [0; 192],
            len: 0,
            output: wire::HandshakeWrite::default(),
        })
    }

    #[allow(clippy::too_many_arguments)]
    fn drive<S: Read + Write>(
        mut self,
        mut io: Wire<S>,
        client: &Client<'_>,
        mut prepared: Prepared,
        pending: &mut Option<Prepared>,
        prior_write: bool,
        save: fn(Self) -> Flight,
        channel: fn(Traffic<H, C, N>) -> Channel,
    ) -> Result<Stream<S>> {
        let sent_full = !self.params.resumed && !self.output.complete;
        if let Err(err) = self.advance(&mut io, client, prior_write, &mut prepared.mode) {
            if stream::retryable(&err) || io.transport_failure() {
                Saved {
                    wire: io.with_io(()),
                    flight: save(self),
                }
                .save(prepared, pending);
            }
            return Err(err);
        }
        let keys = self.keys.unwrap();
        let stream = Stream::new(
            io,
            channel(keys.traffic),
            client,
            Negotiated {
                suite: self.params.suite,
                group: keys.group,
                resumed: self.params.resumed,
                retried: false,
                alpn: self.params.alpn,
                tickets: None,
            },
        );
        if self.params.resumed {
            stream.finish(&self.packet[..self.len], prior_write, prepared, pending)
        } else if !prepared.plaintext.is_empty() {
            stream.finish(&[], prior_write || sent_full, prepared, pending)
        } else {
            Ok(stream)
        }
    }

    // Retain the complete certificate and signed exchange until Done. Only
    // complete messages enter the transcript. A pause can invalidate borrows,
    // so reconstruct slices from the owned buffers before verification.
    fn authenticate<S: Read + Write>(
        &mut self,
        client: &Client<'_>,
        io: &mut Wire<S>,
    ) -> Result<(Master, u16, usize)> {
        let p = &self.params;
        let t = &mut self.transcript;
        let msg = &mut self.msg;
        let proof = &mut self.proof;
        let parse_chain = |bytes| {
            parse::certificate_entries(
                Expected::Certificate {
                    allow_request: false,
                }
                .body(bytes, true)?,
                true,
            )
        };
        let chain = if self.stage == Stage::Certificate {
            io.resume_message(None, msg, false)?;
            t.push(msg);
            self.stage = Stage::Exchange;
            Some(parse_chain(msg.as_slice())?)
        } else {
            None
        };
        if self.stage == Stage::Exchange {
            io.resume_message(None, proof, false)?;
            t.push(proof);
            if p.status && !self.stapled && proof[0] == 22 {
                parse::certificate_status(&proof[4..], true)?;
                self.stapled = true;
                proof.clear();
                io.resume_message(None, proof, false)?;
                t.push(proof);
            }
            self.stage = Stage::Request;
        }
        let exchange = signed_share(
            Expected::ServerKeyExchange {
                allow_status: p.status && !self.stapled,
            }
            .body(proof, true)?,
        )?;
        if self.stage == Stage::Request {
            self.requested = io.resume_handshake(Some(13), None, &mut self.scratch, |request| {
                parse::request12(&request[4..])?;
                t.push(request);
                Ok(())
            })?;
            self.scratch.clear();
            self.stage = Stage::Done;
        }
        io.resume_handshake(None, None, &mut self.scratch, |done| {
            parse::server_done(Expected::ServerHelloDone.body(done, true)?)?;
            t.push(done);
            Ok(())
        })?;
        io.aligned()?;
        let flight = &mut self.packet;
        let mut n = 5;
        if self.requested {
            flight[n..n + 7].copy_from_slice(&[11, 0, 0, 3, 0, 0, 0]);
            n += 7;
        }
        // On a resumed read reconstruct the chain only once Done arrives.
        // Repeated polls must not allocate another long chain each time.
        let cert = match chain {
            Some(chain) => chain,
            None => parse_chain(msg.as_slice())?,
        }
        .verify(client)?;
        let share = verify_share(exchange, &cert, p)?;
        macro_rules! agree {
            ($exchange:ty) => {{
                let exchange = <$exchange>::start()?;
                let public = exchange.public();
                let len = public.len();
                flight[n..n + 5].copy_from_slice(&[16, 0, 0, 1 + len as u8, len as u8]);
                n += 5;
                flight[n..n + len].copy_from_slice(public);
                n += len;
                flight[..5].copy_from_slice(&[22, 3, 3, 0, (n - 5) as u8]);
                t.push(&flight[5..n]);
                let secret = exchange.complete(share.key).map_err(|_| {
                    // Rustls has already queued the public ClientKeyExchange
                    // at this point. Send it before the plaintext fatal alert.
                    let _ = io.io.write_all(&flight[..n]);
                    alert::reject("peer misbehaved: InvalidKeyShare", 47)
                })?;
                let prf = Hmac::<H>::new(secret.bytes());
                let mut master = Master([0; 48]);
                if p.ems {
                    prf.prf(b"extended master secret", t.hash().as_ref(), &mut master.0);
                } else {
                    prf.prf(b"master secret", p.randoms.as_flattened(), &mut master.0);
                }
                master
            }};
        }
        let master = match share.group {
            hello::P384 => agree!(p384::Exchange),
            hello::P256 => agree!(p256::Exchange),
            hello::X25519 => agree!(x25519::Exchange),
            _ => unreachable!(),
        };
        Ok((master, share.group, n))
    }

    fn advance<S: Read + Write>(
        &mut self,
        io: &mut Wire<S>,
        client: &Client<'_>,
        prior_write: bool,
        mode: &mut wire::HandshakeIo,
    ) -> Result<()> {
        if self.keys.is_none() {
            let (master, group, n) = self
                .authenticate(client, io)
                .map_err(|err| alert::plain(&mut io.io, err))?;
            let p = &self.params;
            let session = Session {
                master,
                group,
                suite: p.suite,
                ems: p.ems,
                id: p.id,
                ticket: None,
                expires: None,
            };
            let mut keys = Keys::new(session, p)?;
            self.len = seal_finished(
                &mut keys.traffic.tx,
                &keys.prf,
                &mut self.transcript,
                &mut self.packet,
                n,
            )?;
            self.keys = Some(keys);
            self.stage = Stage::SendFull;
            self.msg.clear();
            self.proof.clear();
        }
        if self.stage == Stage::SendFull {
            self.send(io, prior_write, mode)?;
            self.stage = Stage::Ticket;
        }
        if let Err(err) = self.receive(io, client) {
            return Err(if self.params.resumed {
                alert::plain(&mut io.io, err)
            } else if let Some(code) = alert::reply(&err) {
                alert::protected(
                    &mut io.io,
                    &mut self.keys.as_mut().unwrap().traffic.tx,
                    code,
                    false,
                    err,
                )
            } else {
                err
            });
        }
        if !self.params.resumed {
            return Ok(());
        }
        let keys = self.keys.as_mut().unwrap();
        self.transcript.push(&self.proof);
        self.len = seal_finished(
            &mut keys.traffic.tx,
            &keys.prf,
            &mut self.transcript,
            &mut self.packet,
            0,
        )?;
        Ok(())
    }

    // Only a full handshake needs to send before authenticating the peer.
    fn send<S: Read + Write>(
        &mut self,
        io: &mut Wire<S>,
        prior_write: bool,
        mode: &mut wire::HandshakeIo,
    ) -> Result<()> {
        let bytes = &self.packet[..self.len];
        let result = self
            .output
            .send_finished(&mut io.io, bytes, prior_write, mode);
        if result.is_err() {
            io.read_progress = false;
            io.input = wire::Input::Error;
        }
        result
    }

    fn receive<S: Read>(&mut self, io: &mut Wire<S>, client: &Client<'_>) -> Result<()> {
        let keys = self.keys.as_mut().unwrap();
        let p = &self.params;
        if self.stage == Stage::Ticket {
            if p.ticket {
                io.resume_message(None, &mut self.msg, false)?;
                let (renewal, lifetime) =
                    parse::ticket12(Expected::NewSessionTicket.body(&self.msg, true)?)?;
                self.renewal_len = renewal.len();
                self.lifetime = lifetime;
                self.transcript.push(&self.msg);
            }
            self.stage = Stage::ChangeCipher;
        }
        if self.stage == Stage::ChangeCipher {
            io.resume_change_cipher(&mut self.proof)?;
            self.stage = Stage::Finished;
        }
        io.resume_message(Some(&mut keys.traffic.rx), &mut self.proof, false)
            .inspect_err(|err| {
                // Retire only the offered session, never a concurrent replacement.
                if p.resumed
                    && let Some(cache) = &client.cache
                    && err.get_ref().and_then(|e| e.downcast_ref::<RecordError>())
                        == Some(&RecordError::BadTag)
                {
                    let id = keys.session.as_ref().unwrap().id;
                    cache.lookup(client.host, |state| {
                        if state.session.as_ref().is_some_and(|s| s.id == id) {
                            state.session = None;
                        }
                    });
                }
            })?;
        let finished = Expected::Finished.body(&self.proof, true)?;
        io.aligned()?;
        let mut expected = [0; 12];
        keys.prf.prf(
            b"server finished",
            self.transcript.hash().as_ref(),
            &mut expected,
        );
        if !matches_tag(&expected, finished) {
            return Err(alert::bad_finished());
        }

        // Start the lifetime once, after authenticating the server and before
        // sending an abbreviated client's Finished. A renewal is the last
        // field in the already validated NewSessionTicket message.
        let mut session = keys.session.take().unwrap();
        let renewal = &self.msg[self.msg.len() - self.renewal_len..];
        if (p.id.len != 0 || !renewal.is_empty() || session.ticket.is_some())
            && (client.cache.is_some() || client.clock.is_some())
        {
            let Ok(at) = current_time(client.clock) else {
                deadlib_log::debug!(target: "rustls::client::tls12", "Could not get current time");
                return Ok(());
            };
            let Some(cache) = &client.cache else {
                return Ok(());
            };
            cache.save(client.host, |state| {
                if !renewal.is_empty() {
                    session.ticket = None;
                    let previous = state.session.as_mut().and_then(|s| s.ticket.take());
                    session.ticket = Some(replacement(previous, renewal));
                }
                session.id = p.id;
                session.expires = expiration(at, self.lifetime);
                state.session = Some(session);
            });
        }
        Ok(())
    }
}
