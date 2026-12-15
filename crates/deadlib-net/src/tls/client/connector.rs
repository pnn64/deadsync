//! Shared HTTPS and WebSocket connector. A connection owns its cache handle
//! and can outlive both the caller's host string and the connector.
use super::*;

use super::sessions::Hosts;

/// Immutable TLS settings and a private session cache shared by HTTPS and WSS.
/// Cloning an Arc shares sessions. Building a new connector always starts cold.
pub struct Connector {
    policy: ConnectorBuilder,
    hosts: Option<Arc<Hosts>>,
}

/// Server authentication and negotiation settings for a native TLS client.
/// Defaults match the standard HTTP client, with no ALPN or client certificate.
pub struct ConnectorBuilder {
    clock: Option<Clock>,
    suites: Option<Box<hello::Suites>>,
    builtins: bool,
    custom: Vec<x509::OwnedAnchor>,
    protocols: hello::Protocols,
    enable_sni: bool,
    resume: bool,
}

impl Default for ConnectorBuilder {
    fn default() -> Self {
        Connector::builder()
    }
}

impl ConnectorBuilder {
    /// Replace all trust roots, including the shipped set. An empty set
    /// rejects all server chains. Only supply locally trusted DER certificates.
    pub fn with_root_certificates(
        mut self,
        roots: impl IntoIterator<Item = impl AsRef<[u8]>>,
    ) -> Result<Self> {
        self.builtins = false;
        self.custom.clear();
        let roots = roots.into_iter();
        self.custom.reserve_exact(roots.size_hint().0);
        for der in roots {
            self = self.add_root_certificate(der.as_ref())?;
        }
        Ok(self)
    }

    /// Add one locally trusted CA to the current set. The caller may drop
    /// the DER buffer immediately. Never add a root received from the peer.
    pub fn add_root_certificate(mut self, der: &[u8]) -> Result<Self> {
        self.custom
            .push(x509::OwnedAnchor::from_der(der).map_err(alert::root)?);
        Ok(self)
    }

    /// Advertise these protocol names in order. Only advertise protocols
    /// the calling transport implements, e.g. HTTP/1.1 for HttpAgent.
    pub fn alpn_protocols(mut self, protocols: &[&[u8]]) -> Result<Self> {
        self.protocols = hello::Protocols::new(protocols).map_err(|_| {
            io::Error::new(io::ErrorKind::InvalidInput, "invalid ALPN protocol list")
        })?;
        Ok(self)
    }

    /// Set TLS cipher suite IDs in preference order. Only versions with
    /// at least one configured suite are advertised. An empty list, a
    /// duplicate ID or an unsupported suite returns InvalidInput.
    pub fn cipher_suites(mut self, suites: &[u16]) -> io::Result<Self> {
        let list = hello::Suites::new(suites).ok_or_else(|| {
            io::Error::new(io::ErrorKind::InvalidInput, "invalid TLS cipher suite list")
        })?;
        self.suites = Some(Box::new(list));
        Ok(self)
    }

    /// Supply trusted Unix time in whole seconds for certificate and session
    /// validity. Return None if time is unavailable. The default uses the
    /// system clock. All connections built from this configuration share it.
    pub fn time_provider(
        mut self,
        provider: impl Fn() -> Option<u64> + Send + Sync + 'static,
    ) -> Self {
        self.clock = Some(Arc::new(provider));
        self
    }

    /// Control the ClientHello server name. Certificate name checks always
    /// use the original host, including when SNI is disabled.
    pub fn enable_sni(mut self, enable: bool) -> Self {
        self.enable_sni = enable;
        self
    }

    /// Enable or disable TLS 1.2 sessions, TLS 1.3 tickets and key exchange hints.
    pub fn resumption(mut self, enable: bool) -> Self {
        self.resume = enable;
        self
    }

    pub fn build(self) -> Connector {
        Connector {
            hosts: self.resume.then(Arc::default),
            policy: self,
        }
    }
}

impl Default for Connector {
    fn default() -> Self {
        Self::builder().build()
    }
}

impl Connector {
    pub fn builder() -> ConnectorBuilder {
        ConnectorBuilder {
            clock: None,
            suites: None,
            builtins: true,
            custom: Vec::new(),
            protocols: hello::Protocols::default(),
            enable_sni: true,
            resume: true,
        }
    }

    /// Use the shipped roots and optionally one additional trusted DER certificate.
    pub fn new(extra_root: Option<&[u8]>, resume: bool) -> Result<Self> {
        let mut builder = Self::builder().resumption(resume);
        if let Some(der) = extra_root {
            builder = builder.add_root_certificate(der)?;
        }
        Ok(builder.build())
    }

    pub(super) fn client<'a>(&'a self, host: &'a str) -> Client<'a> {
        Client {
            host,
            suites: self
                .policy
                .suites
                .as_deref()
                .unwrap_or(&hello::Suites::DEFAULT),
            clock: self.policy.clock.as_ref(),
            trust: x509::Trust {
                anchors: if self.policy.builtins {
                    x509::ROOTS
                } else {
                    &[]
                },
                custom: &self.policy.custom,
            },
            alpn: self.policy.protocols.clone(),
            enable_sni: self.policy.enable_sni,
            cache: self.hosts.clone(),
        }
    }

    /// Negotiate immediately when the caller needs the negotiated parameters.
    pub fn connect<S: Read + Write>(&self, host: &str, transport: S) -> Result<Box<Stream<S>>> {
        x509::server_name(host).map_err(|_| io::Error::other("invalid dns name"))?;
        self.client(host).connect(transport).map(Box::new)
    }

    /// Validate the name, reserve a session and obtain initial randomness now.
    /// The first read, write or flush derives the shares and starts socket I/O.
    pub fn open<S: Read + Write>(
        self: &Arc<Self>,
        host: &str,
        transport: S,
    ) -> Result<Box<Connection<S>>> {
        x509::server_name(host).map_err(|_| io::Error::other("invalid dns name"))?;
        let offer = self.client(host).prepare()?;
        // Validated DNS names and IP literals fit inside the unused space
        // in the connection allocation until traffic keys take their place.
        let mut name = [0; 253];
        name[..host.len()].copy_from_slice(host.as_bytes());
        Ok(Box::new(Connection(State::Waiting {
            io: Some(transport),
            config: self.clone(),
            name,
            len: host.len() as u8,
            offer: Some(offer),
        })))
    }
}

/// Blocking TLS stream returned by [Connector::open].
pub struct Connection<S>(State<S>);

// The enclosing connection is already boxed. Reuse its allocation on success.
#[allow(clippy::large_enum_variant)]
enum State<S> {
    Waiting {
        io: Option<S>,
        config: Arc<Connector>,
        name: [u8; 253],
        len: u8,
        offer: Option<Prepared>,
    },
    Failed {
        wire: Wire<S>,
        error: alert::Terminal,
        tail: Vec<u8>,
    },
    Ready(Stream<S>),
}

impl<S> Connection<S> {
    pub(crate) fn transport(&self) -> &S {
        match &self.0 {
            State::Waiting { io, .. } => io.as_ref().unwrap(),
            State::Failed { wire, .. } => &wire.io,
            State::Ready(stream) => stream.transport(),
        }
    }
}

impl<S: Read + Write> Connection<S> {
    // A WouldBlock after consuming part of the server flight completes one
    // poll. Reads, writes and flushes take different actions at that boundary.
    #[inline(never)]
    fn negotiate(&mut self, mode: wire::HandshakeIo) -> Result<()> {
        let State::Waiting {
            io,
            config,
            name,
            len,
            offer,
        } = &mut self.0
        else {
            let State::Failed { wire, error, tail } = &mut self.0 else {
                unreachable!()
            };
            // While the handshake is incomplete every operation polls I/O
            // first. A socket error takes precedence for this call only.
            if !tail.is_empty() {
                // A zero write ends one complete_io call. StreamOwned tries
                // twice before handing the pending output to the operation.
                for _ in 0..2 {
                    while !tail.is_empty() {
                        let n = wire.io.write(tail)?;
                        if n == 0 {
                            break;
                        }
                        tail.drain(..n);
                    }
                    wire.io.flush()?;
                    if tail.is_empty() {
                        break;
                    }
                }
                if !tail.is_empty() {
                    return Ok(());
                }
            }
            wire.poll_failed()?;
            let _ = wire.io.flush();
            return Err(error.error());
        };
        let host = std::str::from_utf8(&name[..usize::from(*len)]).unwrap();
        if let Some(prepared) = offer {
            prepared.mode = mode;
        }
        let stream = match handshake::start(&config.client(host), io.as_mut().unwrap(), offer) {
            Ok(stream) => stream.with_io(()),
            Err(_)
                if offer
                    .as_ref()
                    .is_some_and(|o| o.mode == wire::HandshakeIo::Yielded) =>
            {
                return Ok(());
            }
            Err(err)
                if err.kind() == io::ErrorKind::WouldBlock
                    && offer
                        .as_ref()
                        .and_then(|o| o.paused.as_ref())
                        .is_some_and(handshake::Paused::read_progress) =>
            {
                return Ok(());
            }
            Err(err) => {
                if offer.is_some() {
                    return Err(err);
                }
                let mut transport = io.take().unwrap();
                let (err, tail) = match err.downcast::<alert::Partial>() {
                    Ok(partial) => (partial.error, partial.bytes),
                    Err(err) => {
                        if alert::reply(&err).is_none() {
                            let _ = transport.flush();
                        }
                        (err, Vec::new())
                    }
                };
                // Drop pending plaintext with the handshake. No retry may
                // start a second ClientHello or transmit that plaintext.
                self.0 = State::Failed {
                    wire: Wire::empty(transport),
                    error: alert::Terminal::remember(&err),
                    tail,
                };
                return Err(err);
            }
        };
        self.0 = State::Ready(stream.with_io(io.take().unwrap()));
        Ok(())
    }

    #[cold]
    fn buffered_write(&mut self, data: &[u8]) -> Result<usize> {
        let State::Waiting {
            offer: Some(offer), ..
        } = &mut self.0
        else {
            unreachable!()
        };
        let accepted = offer.plaintext.push(data);
        // StreamOwned attempts one more round of I/O after accepting
        // plaintext. The caller must never resubmit those bytes on error.
        let _ = self.negotiate(wire::HandshakeIo::Buffered);
        Ok(accepted)
    }

    // Only the first read can have to poll a partial handshake. Keep
    // the retry loop out of the established stream's buffered path.
    #[cold]
    fn first_read(&mut self, out: &mut [u8]) -> Result<usize> {
        loop {
            self.negotiate(wire::HandshakeIo::Prior)?;
            match &mut self.0 {
                State::Ready(stream) => return stream.read(out),
                State::Waiting { offer: Some(o), .. } if o.mode != wire::HandshakeIo::Yielded => {
                    continue;
                }
                _ if out.is_empty() => return Ok(0),
                _ => return Err(io::ErrorKind::WouldBlock.into()),
            }
        }
    }
}
impl<S: Read + Write> Read for Connection<S> {
    #[inline(always)]
    fn read(&mut self, out: &mut [u8]) -> Result<usize> {
        match &mut self.0 {
            State::Ready(stream) => stream.read(out),
            _ => self.first_read(out),
        }
    }
}
impl<S: Read + Write> Write for Connection<S> {
    fn write(&mut self, data: &[u8]) -> Result<usize> {
        if !matches!(self.0, State::Ready(_)) {
            self.negotiate(wire::HandshakeIo::Prior)?;
        }
        match &mut self.0 {
            State::Ready(stream) => stream.write(data),
            State::Waiting { .. } => self.buffered_write(data),
            State::Failed { error, .. } => Err(error.error()),
        }
    }
    fn flush(&mut self) -> Result<()> {
        if !matches!(self.0, State::Ready(_)) {
            self.negotiate(wire::HandshakeIo::Flush)?;
        }
        match &mut self.0 {
            State::Ready(stream) => stream.flush(),
            State::Waiting { io, .. } => io.as_mut().unwrap().flush(),
            State::Failed { wire, tail, .. } => {
                while !tail.is_empty() {
                    match wire.io.write(tail) {
                        Ok(0) => return Err(io::ErrorKind::WriteZero.into()),
                        Ok(n) => {
                            tail.drain(..n);
                        }
                        Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                        Err(e) => return Err(e),
                    }
                }
                wire.io.flush()
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn pending_connection_owns_its_name_and_keeps_the_socket_on_failure() {
        let config = Arc::new(Connector::default());
        let host = format!("{}{}", ("a".repeat(63) + ".").repeat(3), "d".repeat(61));
        assert_eq!(host.len(), 253);
        assert!(
            config
                .open(&(host.clone() + "d"), io::Cursor::new(Vec::new()))
                .is_err()
        );
        let mut connection = config.open(&host, io::Cursor::new(Vec::new())).unwrap();
        drop(host);
        drop(config);
        assert!(connection.transport().get_ref().is_empty());
        // The cursor has no server reply. The failed stream must retain
        // the socket and never start another handshake on it.
        assert!(connection.flush().is_err());
        let hello = connection.transport().get_ref();
        assert_eq!(hello.first(), Some(&22));
        let sent = hello.len();
        assert!(connection.flush().is_err());
        assert_eq!(connection.transport().get_ref().len(), sent);
    }

    #[test]
    fn polling_a_partial_record_keeps_one_hello_and_the_saved_header() {
        #[derive(Default)]
        struct Socket {
            reads: u8,
            writes: u8,
        }
        impl Read for Socket {
            fn read(&mut self, out: &mut [u8]) -> Result<usize> {
                self.reads += 1;
                let bytes: &[u8] = match self.reads {
                    1 => &[21, 3, 3],
                    2 | 3 => return Err(io::ErrorKind::WouldBlock.into()),
                    4 => return Err(io::ErrorKind::TimedOut.into()),
                    5 => &[0, 2, 2, 40],
                    _ => panic!("read past the fatal alert"),
                };
                out[..bytes.len()].copy_from_slice(bytes);
                Ok(bytes.len())
            }
        }
        impl Write for Socket {
            fn write(&mut self, buf: &[u8]) -> Result<usize> {
                self.writes += 1;
                assert_eq!(buf.first(), Some(&22));
                Ok(buf.len())
            }
            fn flush(&mut self) -> Result<()> {
                Ok(())
            }
        }
        let mut stream = Arc::new(Connector::default())
            .open("localhost", Socket::default())
            .unwrap();
        stream.flush().unwrap();
        assert_eq!(
            stream.flush().unwrap_err().kind(),
            io::ErrorKind::WouldBlock
        );
        assert_eq!(
            stream.read(&mut [0]).unwrap_err().kind(),
            io::ErrorKind::TimedOut
        );
        assert_eq!(
            stream.flush().unwrap_err().to_string(),
            "received fatal alert: HandshakeFailure"
        );
        assert_eq!(stream.transport().writes, 1);
    }

    #[test]
    fn session_stores_are_private_and_optional() {
        let c = Connector::default();
        let other = Connector::default();
        assert!(!Arc::ptr_eq(
            c.hosts.as_ref().unwrap(),
            other.hosts.as_ref().unwrap()
        ));
        assert!(Connector::new(None, false).unwrap().hosts.is_none());
    }

    #[test]
    fn configuration_validates_inputs_and_replaces_the_default_store() {
        let c = Connector::builder()
            .with_root_certificates(std::iter::empty::<&[u8]>())
            .unwrap()
            .alpn_protocols(&[b"http/1.1"])
            .unwrap()
            .enable_sni(false)
            .resumption(false)
            .build();
        assert!(!c.policy.builtins && c.policy.custom.is_empty());
        assert!(!c.policy.enable_sni && c.hosts.is_none());
        assert_eq!(
            c.policy
                .protocols
                .get(c.policy.protocols.select(b"http/1.1")),
            Some(b"http/1.1".as_slice())
        );
        assert!(Connector::default().policy.builtins);
        let err = Connector::builder()
            .add_root_certificate(&[0x30, 0])
            .err()
            .unwrap();
        assert_eq!(err.kind(), io::ErrorKind::InvalidData);
        assert_eq!(err.to_string(), "invalid peer certificate: BadEncoding");
        assert_eq!(alert::reply(&err), None);
        assert!(Connector::builder().alpn_protocols(&[b""]).is_err());
        assert!(Connector::builder().alpn_protocols(&[&[0; 256]]).is_err());
        assert!(
            Connector::builder()
                .alpn_protocols(&[&[1; 255][..]; 256])
                .is_err()
        );
        assert!(Connector::builder().alpn_protocols(&[&[1; 255]]).is_ok());
    }
}
