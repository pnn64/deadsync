//! TLS 1.3 after ServerHello. Keep the receiver, transcript and partial
//! message together so pausing never decrypts or hashes a record twice.
use super::*;

pub(in super::super) struct Saved {
    wire: Wire<()>,
    step: Step,
}

// Saved lives in one box only while paused. Keep the common path stack-only.
#[allow(clippy::large_enum_variant)]
pub(super) enum Step {
    Aes128(Reading<Sha256, Aes<16>, 16>),
    Aes256(Reading<Sha384, Aes<32>, 32>),
    ChaCha(Reading<Sha256, ChaCha, 32>),
}

impl Saved {
    pub(super) fn read_progress(&self) -> bool {
        self.wire.read_progress
    }

    pub(super) fn resume<S: Read + Write>(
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
                    Step::$variant,
                    Channel::$variant,
                )
            };
        }
        match self.step {
            Step::Aes128(state) => resume!(state, Aes128),
            Step::Aes256(state) => resume!(state, Aes256),
            Step::ChaCha(state) => resume!(state, ChaCha),
        }
    }

    #[cold]
    fn save(
        self,
        mut prepared: Prepared,
        pending: &mut Option<Prepared>,
        err: io::Error,
    ) -> io::Error {
        if stream::retryable(&err) || self.wire.transport_failure() {
            match &mut prepared.paused {
                Some(Paused::Protected(slot)) => **slot = Some(self),
                _ => prepared.paused = Some(Paused::Protected(Box::new(Some(self)))),
            }
            *pending = Some(prepared);
        }
        err
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Expect {
    Extensions,
    Request,
    Certificate,
    Proof,
    Finished,
}

pub(super) struct Reading<H: Hash, C: Cipher, const N: usize> {
    hs: schedule::Handshake<H>,
    rx: Receiver<C>,
    negotiated: stream::Negotiated,
    offer: hello::server::EncryptedOffer,
    msg: Vec<u8>,
    proof: Vec<u8>,
    expect: Expect,
    requested: bool,
}

impl<H: Hash, C: Cipher, const N: usize> Reading<H, C, N> {
    pub(super) fn new(
        hs: schedule::Handshake<H>,
        negotiated: stream::Negotiated,
        offer: hello::server::EncryptedOffer,
        msg: Vec<u8>,
        proof: Vec<u8>,
    ) -> Result<Self> {
        Ok(Self {
            rx: receiver::<H, C, N>(&hs.server)?,
            hs,
            negotiated,
            offer,
            msg,
            proof,
            expect: Expect::Extensions,
            requested: false,
        })
    }

    fn receive<S: Read>(&mut self, io: &mut Wire<S>, client: &Client<'_>) -> Result<()> {
        let Self {
            hs,
            rx,
            negotiated,
            offer,
            msg,
            proof,
            expect,
            requested,
        } = self;
        if *expect == Expect::Extensions {
            io.resume_handshake(None, Some(rx), msg, |bytes| {
                Expected::EncryptedExtensions.body(bytes, false)?;
                negotiated.alpn = offer.read(&client.alpn, bytes).map_err(protocol)?.alpn;
                hs.transcript.push(bytes);
                Ok(())
            })?;
            msg.clear();
            events::alpn(client.alpn.get(negotiated.alpn));
            *expect = if negotiated.resumed {
                Expect::Finished
            } else {
                Expect::Request
            };
        }
        if *expect == Expect::Request {
            *requested = io.resume_handshake(Some(13), Some(rx), msg, |request| {
                parse::request(&request[4..])?;
                hs.transcript.push(request);
                Ok(())
            })?;
            msg.clear();
            *expect = Expect::Certificate;
        }
        if matches!(*expect, Expect::Certificate | Expect::Proof) {
            let cert = if *expect == Expect::Certificate {
                io.resume_message(Some(rx), msg, true)?;
                let data = Expected::Certificate {
                    allow_request: !*requested,
                }
                .body(msg, false)?;
                let cert = parse::certificate(data, client, false)?;
                hs.transcript.push(msg);
                *expect = Expect::Proof;
                cert
            } else {
                parse::verified_leaf(&msg[4..])?
            };
            io.resume_message(Some(rx), proof, true)?;
            let (scheme, signature) = Expected::CertificateVerify
                .body(proof, false)
                .and_then(|data| parse::signature(data, false))?;
            cert.verify_proof(hs.transcript.hash().as_ref(), scheme, signature)
                .map_err(|e| alert::handshake_signature(&cert, scheme, e))?;
            hs.transcript.push(proof);
            msg.clear();
            *expect = Expect::Finished;
        }
        io.resume_message(Some(rx), msg, true)?;
        Expected::Finished.body(msg, false)?;
        io.aligned()
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn drive<S: Read + Write>(
        mut self,
        mut io: Wire<S>,
        client: &Client<'_>,
        prepared: Prepared,
        pending: &mut Option<Prepared>,
        prior_write: bool,
        save: fn(Self) -> Step,
        channel: fn(Traffic<H, C, N>) -> Channel,
    ) -> Result<Stream<S>> {
        let send_ccs = !self.negotiated.retried;
        if let Err(err) = self.receive(&mut io, client) {
            let err = if let Some(code) = alert::reply(&err)
                && let Ok(mut tx) = sender::<H, C, N>(&self.hs.client)
            {
                alert::protected(&mut io.io, &mut tx, code, send_ccs, err)
            } else {
                err
            };
            return Err(Saved {
                wire: io.with_io(()),
                step: save(self),
            }
            .save(prepared, pending, err));
        }
        let Self {
            hs,
            mut negotiated,
            requested,
            msg,
            ..
        } = self;
        let finished = &msg[4..];
        let mut tx = sender::<H, C, N>(&hs.client)?;
        let extra: &[u8] = if requested {
            &[11, 0, 0, 4, 0, 0, 0, 0]
        } else {
            &[]
        };
        let app = hs
            .verify(finished, extra)
            .map_err(|_| alert::bad_finished())
            .map_err(|err| match alert::reply(&err) {
                Some(code) => alert::protected(&mut io.io, &mut tx, code, send_ccs, err),
                None => err,
            })?;
        let mut outgoing = [0; 60];
        outgoing[..extra.len()].copy_from_slice(extra);
        let n = extra.len() + 4 + H::LEN;
        outgoing[extra.len()..extra.len() + 4].copy_from_slice(&[20, 0, 0, H::LEN as u8]);
        outgoing[extra.len() + 4..n].copy_from_slice(app.client_finished.as_ref());
        let mut wire = [0; 96];
        let prefix = if send_ccs {
            wire[..6].copy_from_slice(wire::CCS);
            6
        } else {
            0
        };
        let len = tx
            .seal(22, &outgoing[..n], &mut wire[prefix..])
            .map_err(|_| invalid("client Finished"))?
            .len();
        // The peer is authenticated even if writing our Finished fails.
        // Publish the hint and retire the TLS 1.2 session together before I/O.
        if let Some(cache) = &client.cache {
            negotiated.tickets = Some(cache.save(client.host, |state| {
                state.session = None;
                state.hint = Some(negotiated.group);
            }));
        }

        Stream::new(io, channel(Traffic::new(app)?), client, negotiated).finish(
            &wire[..prefix + len],
            prior_write,
            prepared,
            pending,
        )
    }
}
