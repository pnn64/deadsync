use super::super::schedule;
use super::*;
use parse::Expected;
use stream::{Channel, Traffic};

// Every initial random draw, including any rejected NIST candidates, must
// finish in open(). Only the selected seeds survive until the first I/O.
pub(super) struct Initial {
    random: [u8; 66],
    shares: Seeds,
}

enum Seeds {
    Tls12,
    Cold(mlkem768::HybridSeed, p384::Seed),
    Hybrid(mlkem768::HybridSeed),
    P384(p384::Seed),
    X25519(x25519::Seed),
    P256(p256::Seed),
}

fn fill<const N: usize>(out: &mut [u8; N]) -> Result<()> {
    #[cfg(test)]
    if super::tests::entropy::fail_draw() {
        return Err(random_error());
    }
    deadlib_random::try_os_seed(out).map_err(|_| random_error())
}

#[cold]
fn random_error() -> io::Error {
    io::Error::other("failed to get random bytes")
}

impl Initial {
    pub(super) fn new(group: Option<u16>, tls13: bool) -> Result<Self> {
        let mut random = [0; 66];
        fill(&mut random)?;
        Ok(Self {
            random,
            shares: if tls13 {
                Seeds::new(group)?
            } else {
                Seeds::Tls12
            },
        })
    }
}

impl Seeds {
    fn new(group: Option<u16>) -> Result<Self> {
        Ok(match group {
            None => Self::Cold(
                mlkem768::HybridSeed::generate(fill, fill)?,
                p384::Seed::generate(fill)?,
            ),
            Some(hello::HYBRID) => Self::Hybrid(mlkem768::HybridSeed::generate(fill, fill)?),
            Some(hello::P384) => Self::P384(p384::Seed::generate(fill)?),
            Some(hello::X25519) => Self::X25519(x25519::Seed::generate(fill)?),
            Some(hello::P256) => Self::P256(p256::Seed::generate(fill)?),
            _ => return Err(invalid("unknown group")),
        })
    }

    fn expand(self) -> Exchanges {
        let mut keys = Exchanges::default();
        match self {
            Self::Tls12 => (),
            Self::Cold(hybrid, p384) => {
                keys.hybrid = Some(hybrid.expand());
                keys.p384 = Some(p384.expand());
            }
            Self::Hybrid(seed) => keys.hybrid = Some(seed.expand()),
            Self::P384(seed) => keys.p384 = Some(seed.expand()),
            Self::X25519(seed) => keys.x = Some(seed.expand()),
            Self::P256(seed) => keys.p256 = Some(seed.expand()),
        }
        keys
    }
}

#[derive(Default)]
struct Exchanges {
    hybrid: Option<mlkem768::Hybrid>,
    p384: Option<p384::Exchange>,
    x: Option<x25519::Exchange>,
    p256: Option<p256::Exchange>,
}
impl Exchanges {
    fn shares<'a>(&'a self, out: &'a mut [Share<'a>; 2]) -> &'a [Share<'a>] {
        let mut n = 0;
        let mut add = |group, key: &'a [u8]| {
            out[n] = Share { group, key };
            n += 1;
        };
        if let Some(k) = &self.hybrid {
            add(hello::HYBRID, k.public());
        }
        if let Some(k) = &self.p384 {
            add(hello::P384, k.public());
        }
        if let Some(k) = &self.x {
            add(hello::X25519, k.public());
        }
        if let Some(k) = &self.p256 {
            add(hello::P256, k.public());
        }
        &out[..n]
    }
    fn agree<H: Hash>(
        self,
        peer: Share<'_>,
        t: Transcript<H>,
        psk: Option<&Secret<H>>,
    ) -> Result<schedule::Handshake<H>> {
        macro_rules! complete {
            ($k:expr) => {{
                let secret = $k
                    .ok_or_else(|| invalid("missing private share"))?
                    .complete(peer.key)
                    .map_err(|_| alert::reject("peer misbehaved: InvalidKeyShare", 47))?;
                Ok(t.handshake(secret.bytes(), psk))
            }};
        }
        match peer.group {
            hello::HYBRID => complete!(self.hybrid),
            hello::P384 => complete!(self.p384),
            hello::P256 => complete!(self.p256),
            hello::X25519 => complete!(self.x),
            _ => Err(invalid("unoffered group")),
        }
    }
}

type History<'a> = Option<(&'a [u8], &'a [u8])>;
fn transcript<H: ScheduleHash>(history: History<'_>, ch: &[u8]) -> Transcript<H> {
    let mut t = history.map_or_else(Transcript::default, |(first, hrr)| {
        Transcript::after_retry(first, hrr)
    });
    t.push(ch);
    t
}

fn encode(
    offer: &ClientHello<'_>,
    ticket: Option<&Ticket>,
    history: History<'_>,
) -> Result<Vec<u8>> {
    let size =
        2048 + match offer.resume {
            Resume::Tls12(t) => t.len(),
            Resume::Tls13 { ticket, .. } => ticket.len(),
            Resume::Disabled | Resume::Fresh => 0,
        } + offer.retry.and_then(|r| r.cookie).map_or(0, <[u8]>::len)
            + offer.alpn.wire().len();
    let mut buf = vec![0; size];
    let len = match ticket.map(|t| &t.key) {
        Some(Psk::Short(k)) => {
            offer.encode_resuming(&mut buf, |part| k.binder(&transcript(history, part)))
        }
        Some(Psk::Long(k)) => {
            offer.encode_resuming(&mut buf, |part| k.binder(&transcript(history, part)))
        }
        None => offer.encode(&mut buf).map(|p| &*p),
    }
    .map_err(protocol)?
    .len();
    buf.truncate(len);
    Ok(buf)
}

#[derive(Default)]
struct Flight {
    hello: Vec<u8>,
    output: wire::HandshakeWrite,
    response: Vec<u8>,
}

impl Flight {
    fn exchange<S: Read + Write>(
        &mut self,
        io: &mut Wire<S>,
        offer: &ClientHello<'_>,
        prior_write: bool,
        mode: &mut wire::HandshakeIo,
    ) -> Result<()> {
        let retry = offer.retry.is_some();
        let wrote = prior_write || !self.output.complete;
        if let Err(err) = self
            .output
            .send(&mut io.io, &self.hello, retry, prior_write, mode)
        {
            // A blocked write cannot be reported as a successful read poll.
            io.read_progress = false;
            io.input = wire::Input::Error;
            return Err(err);
        }
        // While this call has written handshake bytes, complete_io flushes
        // before each further socket read. Use the record reader's one-read
        // boundary so a failed flush leaves the next fragment untouched.
        let mut progress = io.read_progress;
        if wrote {
            io.input = wire::Input::Poll;
            io.read_progress = false;
        }
        let result = loop {
            let result = io.resume_message(None, &mut self.response, true);
            progress |= io.read_progress;
            if io.input != wire::Input::Poll {
                break result;
            }
            if !matches!(&result, Err(e) if e.kind() == io::ErrorKind::WouldBlock) {
                io.input = wire::Input::Read;
                break result;
            }
            io.read_progress = false;
            if let Err(err) = io.io.flush() {
                io.input = wire::Input::Error;
                return Err(err);
            }
        };
        io.read_progress = progress;
        result
            .and_then(|()| {
                Expected::ServerHello {
                    allow_retry: offer.suites.tls13 && !retry,
                }
                .body(&self.response, true)
                .map(|_| ())
            })
            .map_err(|err| alert::plain(&mut io.io, err))
    }
}

// A validated HelloRetryRequest borrows its cookie from the first response.
// Retain the range so the flight can move without copying the cookie.
struct Second {
    suite: u16,
    group: Option<u16>,
    cookie: Option<std::ops::Range<usize>>,
    flight: Flight,
}

impl Second {
    fn request<'a>(&self, response: &'a [u8]) -> hello::Retry<'a> {
        hello::Retry {
            suite: self.suite,
            group: self.group,
            cookie: self.cookie.clone().map(|r| &response[r]),
        }
    }
}

mod protected;

pub(super) enum Paused {
    Ready(Box<Option<Stream<()>>>),
    Hello(Box<HelloPause>),
    Tls12(Box<Option<tls12::Saved>>),
    Protected(Box<Option<protected::Saved>>),
}
impl Paused {
    pub(super) fn read_progress(&self) -> bool {
        match self {
            Self::Ready(_) => false,
            Self::Hello(saved) => saved.wire.as_ref().unwrap().read_progress,
            Self::Tls12(saved) => saved.as_ref().as_ref().unwrap().read_progress(),
            Self::Protected(saved) => saved.as_ref().as_ref().unwrap().read_progress(),
        }
    }
}

pub(super) struct HelloPause {
    wire: Option<Wire<()>>,
    random: [u8; 66],
    keys: Exchanges,
    primary: Flight,
    retry: Option<Second>,
}

impl HelloPause {
    #[cold]
    fn save(
        self,
        mut prepared: Prepared,
        pending: &mut Option<Prepared>,
        err: io::Error,
    ) -> io::Error {
        if stream::retryable(&err) || self.wire.as_ref().is_some_and(Wire::transport_failure) {
            match &mut prepared.paused {
                Some(Paused::Hello(saved)) => **saved = self,
                _ => prepared.paused = Some(Paused::Hello(Box::new(self))),
            }
            *pending = Some(prepared);
        }
        err
    }
}

pub(super) fn start<S: Read + Write>(
    client: &Client<'_>,
    transport: S,
    pending: &mut Option<Prepared>,
) -> Result<Stream<S>> {
    let mut prepared = pending.take().ok_or_else(|| invalid("TLS stream failed"))?;
    if let Some(Paused::Ready(saved)) = &mut prepared.paused {
        return saved
            .take()
            .unwrap()
            .with_io(transport)
            .resume_ready(prepared, pending);
    }
    if let Some(Paused::Tls12(saved)) = &mut prepared.paused {
        return saved
            .take()
            .unwrap()
            .resume(transport, client, prepared, pending);
    }
    if let Some(Paused::Protected(saved)) = &mut prepared.paused {
        return saved
            .take()
            .unwrap()
            .resume(transport, client, prepared, pending);
    }
    let (mut io, random, mut keys, mut primary, mut saved_retry) =
        if let Some(Paused::Hello(state)) = &mut prepared.paused {
            let mut wire = state.wire.take().unwrap().with_io(transport);
            wire.read_progress = false;
            wire.input = wire::Input::Read;
            (
                wire,
                state.random,
                std::mem::take(&mut state.keys),
                std::mem::take(&mut state.primary),
                state.retry.take(),
            )
        } else {
            let initial = prepared.initial.take().unwrap();
            (
                Wire::new(transport),
                initial.random,
                initial.shares.expand(),
                Flight::default(),
                None,
            )
        };
    let ticket = &prepared.ticket;
    let session = &prepared.session;
    let base = ClientHello {
        suites: client.suites,
        random: random[..32].try_into().unwrap(),
        session: session.as_ref().and_then(|s| s.id()).unwrap_or(
            if client.suites.tls13 || session.is_some() {
                &random[32..64]
            } else {
                &[]
            },
        ),
        seed: u16::from_be_bytes([random[64], random[65]]),
        dns: if client.enable_sni {
            x509::server_name(client.host).map_err(cert_error)?
        } else {
            None
        },
        alpn: &client.alpn,
        shares: &[],
        resume: match (ticket, session) {
            (Some(t), _) => t.offer(prepared.at),
            (_, Some(s)) => Resume::Tls12(s.ticket()),
            _ if client.cache.is_none() => Resume::Disabled,
            _ => Resume::Fresh,
        },
        retry: None,
    };
    let mut storage = [Share { group: 0, key: &[] }; 2];
    let offer = ClientHello {
        shares: keys.shares(&mut storage),
        ..base
    };
    let wrote_first = !primary.output.complete;
    let mut prior_write = wrote_first;
    let mut reply = if let Some(saved) = &saved_retry {
        Reply::Retry(saved.request(&primary.response))
    } else {
        if primary.hello.is_empty() {
            primary.hello = encode(&offer, ticket.as_ref(), None)?;
        }
        if let Err(err) = primary.exchange(&mut io, &offer, false, &mut prepared.mode) {
            return Err(HelloPause {
                wire: Some(io.with_io(())),
                random,
                keys,
                primary,
                retry: None,
            }
            .save(prepared, pending, err));
        }
        offer
            .server(&primary.response)
            .map_err(protocol)
            .map_err(|err| alert::plain(&mut io.io, err))?
    };
    if let Reply::Tls12 {
        suite,
        random,
        session: id,
        extensions,
    } = reply
    {
        events::alpn(client.alpn.get(extensions.alpn));
        events::suite(suite);
        let params = tls12::Params {
            suite,
            randoms: [*base.random, *random],
            ems: extensions.extended_master_secret,
            ticket: extensions.ticket,
            status: extensions.status,
            alpn: extensions.alpn,
            id: tls12::Id::new(id),
            resumed: session.is_some() && id == base.session,
        };
        return tls12::connect(
            client,
            io,
            params,
            prepared,
            pending,
            (primary.hello, primary.response),
            prior_write,
        );
    }
    if saved_retry.is_none() {
        io.select_tls13();
        // TLS 1.3 changes keys after ServerHello.
        io.aligned().map_err(|err| alert::plain(&mut io.io, err))?;
    }
    let first = &primary.hello;
    let response = &primary.response;
    let mut history = None;
    let mut ch = first;
    let mut sh = response;
    let mut second;
    let encrypted_offer = if let Reply::Retry(retry) = reply {
        let continuing = saved_retry.is_some();
        if !continuing && let Some(group) = retry.group {
            // Only a new group requested by the peer needs fresh entropy here.
            keys = Seeds::new(Some(group))?.expand();
        }
        history = Some((first.as_slice(), response.as_slice()));
        let mut storage = [Share { group: 0, key: &[] }; 2];
        let retry_offer = ClientHello {
            shares: keys.shares(&mut storage),
            retry: Some(retry),
            ..base
        };
        second = if let Some(saved) = saved_retry.take() {
            saved.flight
        } else {
            Flight {
                hello: encode(&retry_offer, ticket.as_ref(), history)?,
                ..Flight::default()
            }
        };
        prior_write |= !second.output.complete;
        if let Err(err) = second.exchange(&mut io, &retry_offer, wrote_first, &mut prepared.mode) {
            let cookie = retry.cookie.map(|cookie| {
                let start = cookie.as_ptr().addr() - response.as_ptr().addr();
                start..start + cookie.len()
            });
            let saved = Second {
                suite: retry.suite,
                group: retry.group,
                cookie,
                flight: second,
            };
            return Err(HelloPause {
                wire: Some(io.with_io(())),
                random,
                keys,
                primary,
                retry: Some(saved),
            }
            .save(prepared, pending, err));
        }
        ch = &second.hello;
        sh = &second.response;
        io.aligned().map_err(|err| alert::plain(&mut io.io, err))?;
        reply = retry_offer
            .server(sh)
            .map_err(protocol)
            .map_err(|err| alert::plain(&mut io.io, err))?;
        retry_offer.encrypted_offer()
    } else {
        offer.encrypted_offer()
    };
    let Reply::Tls13 {
        share,
        suite,
        resumed,
    } = reply
    else {
        return Err(invalid("expected TLS 1.3 ServerHello"));
    };
    events::suite(suite);
    let negotiated = stream::Negotiated {
        suite,
        group: share.group,
        resumed,
        retried: history.is_some(),
        alpn: None,
        tickets: None,
    };
    macro_rules! negotiate {
        ($h:ty,$c:ty,$n:literal,$variant:ident) => {{
            let mut t = transcript::<$h>(history, ch);
            t.push(sh);
            let accepted = if resumed {
                Some(
                    ticket
                        .as_ref()
                        .and_then(|p| <$h as Hash>::as_psk(&p.key))
                        .ok_or_else(|| invalid("incompatible ticket"))?,
                )
            } else {
                None
            };
            // Until agreement succeeds there are no handshake traffic keys.
            let hs = keys
                .agree(share, t, accepted)
                .map_err(|err| alert::plain(&mut io.io, err))?;
            // The transcript and shared secret no longer borrow either hello.
            // Reuse their buffers for Certificate and CertificateVerify.
            primary.hello.clear();
            primary.response.clear();
            let flight = protected::Reading::<$h, $c, $n>::new(
                hs,
                negotiated,
                encrypted_offer,
                primary.hello,
                primary.response,
            )?;
            flight.drive(
                io,
                client,
                prepared,
                pending,
                prior_write,
                protected::Step::$variant,
                Channel::$variant,
            )
        }};
    }
    match suite {
        0x1301 => negotiate!(Sha256, Aes<16>, 16, Aes128),
        0x1302 => negotiate!(Sha384, Aes<32>, 32, Aes256),
        0x1303 => negotiate!(Sha256, ChaCha, 32, ChaCha),
        _ => Err(invalid("unknown cipher suite")),
    }
}
