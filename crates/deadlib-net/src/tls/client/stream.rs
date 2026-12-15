use super::*;
use wire::{Input, MAX, Open};

pub(super) struct Traffic<H: Hash, C: Cipher, const N: usize> {
    pub(super) rx: Receiver<C>,
    pub(super) tx: Sender<C>,
    pub(super) app: Option<Application<H>>,
}
impl<H: Hash, C: Cipher, const N: usize> Traffic<H, C, N> {
    pub fn new(app: Application<H>) -> Result<Self> {
        Ok(Self {
            rx: receiver::<H, C, N>(&app.server)?,
            tx: sender::<H, C, N>(&app.client)?,
            app: Some(app),
        })
    }
    fn update(&mut self, write: bool) -> Result<()> {
        let app = self
            .app
            .as_mut()
            .ok_or_else(|| invalid("TLS 1.2 KeyUpdate"))?;
        if write {
            app.client = app.client.next_secret();
            self.tx = sender::<H, C, N>(&app.client)?;
        } else {
            app.server = app.server.next_secret();
            self.rx = receiver::<H, C, N>(&app.server)?;
        }
        Ok(())
    }
    fn ticket(&self, nonce: &[u8]) -> Result<Psk> {
        self.app
            .as_ref()
            .ok_or_else(|| invalid("late TLS 1.2 ticket"))?
            .ticket(nonce)
            .map(H::wrap)
            .ok_or_else(|| invalid("ticket nonce"))
    }
}
pub(super) enum Channel {
    Aes128(Traffic<Sha256, Aes<16>, 16>),
    Aes256(Traffic<Sha384, Aes<32>, 32>),
    ChaCha(Traffic<Sha256, ChaCha, 32>),
}
macro_rules! dispatch {
    ($keys:expr,$k:ident,$f:expr) => {
        match $keys {
            Channel::Aes128($k) => $f,
            Channel::Aes256($k) => $f,
            Channel::ChaCha($k) => $f,
        }
    };
}
// Five bytes of handshake payload, inner content type, tag and header.
const UPDATE_LEN: usize = 5 + 1 + 16 + 5;
// The default Rustls send buffer accepts 64 KiB of plaintext per
// write, less any queued KeyUpdate. Record overhead is additional.
const WRITE_LIMIT: usize = 4 * MAX;
const MAX_OVERHEAD: usize = 5 + 8 + 16;

// Plaintext accepted on a partial handshake poll. Keep each write's
// record boundaries and apply one shared limit to the whole queue.
#[derive(Default)]
pub(super) struct Pending {
    first: Option<Box<[u8]>>,
    rest: Vec<Box<[u8]>>,
    len: usize,
    records: usize,
}

impl Pending {
    pub(super) fn is_empty(&self) -> bool {
        self.len == 0
    }

    pub(super) fn push(&mut self, bytes: &[u8]) -> usize {
        let n = bytes.len().min(WRITE_LIMIT - self.len);
        if n != 0 {
            let part = Box::from(&bytes[..n]);
            if self.first.is_none() {
                self.first = Some(part);
            } else {
                self.rest.push(part);
            }
            self.len += n;
            self.records += n.div_ceil(MAX);
        }
        n
    }
}
impl Drop for Pending {
    fn drop(&mut self) {
        for part in self.first.iter_mut().chain(&mut self.rest) {
            super::super::kdf::wipe(part);
        }
    }
}

impl Channel {
    // Seal the reply with the current write key, then retire it. Multiple
    // requests before our next write require only one reply (RFC 8446 4.6.3).
    fn key_update(&mut self, requested: bool, out: &mut Output) -> Result<()> {
        if requested && !out.update_pending {
            let frame = dispatch!(self, k, k.tx.seal(22, &[24, 0, 0, 1, 0], &mut out.update))
                .map_err(|_| invalid("KeyUpdate encryption failed"))?;
            debug_assert_eq!(frame.len(), UPDATE_LEN);
            dispatch!(self, k, k.update(true))?;
            out.update_pending = true;
        }
        dispatch!(self, k, k.update(false))
    }

    fn rx(&mut self) -> &mut dyn Open {
        dispatch!(self, k, &mut k.rx)
    }
    fn write(
        &mut self,
        io: &mut impl Write,
        kind: u8,
        msg: &[u8],
        pending: &mut Output,
    ) -> Result<()> {
        // A short HTTP request should not clear a full record buffer.
        // Include room for an optional KeyUpdate before the first record.
        const ONE: usize = MAX_OVERHEAD + UPDATE_LEN;
        match msg.len() {
            0..=1024 => self.batch::<{ 1024 + ONE }>(io, kind, msg, pending),
            1025..=MAX => self.batch::<{ MAX + ONE }>(io, kind, msg, pending),
            n if n <= MAX * 2 => {
                self.batch::<{ MAX * 2 + MAX_OVERHEAD * 2 + UPDATE_LEN }>(io, kind, msg, pending)
            }
            _ => self.batch::<{ WRITE_LIMIT + MAX_OVERHEAD * 4 }>(io, kind, msg, pending),
        }
    }

    // Keep each stack frame independent. Seal the entire batch before
    // sending anything so a short write only queues ciphertext.
    #[inline(never)]
    fn batch<const CAP: usize>(
        &mut self,
        io: &mut impl Write,
        kind: u8,
        msg: &[u8],
        pending: &mut Output,
    ) -> Result<()> {
        let mut buf = [0; CAP];
        let mut end = pending.prefix(&mut buf);
        debug_assert!(end + msg.len() <= WRITE_LIMIT);
        for part in msg.chunks(MAX) {
            end += dispatch!(self, k, k.tx.seal(kind, part, &mut buf[end..]))
                .map_err(|_| invalid("record encryption failed"))?
                .len();
        }
        pending.submit(io, &buf[..end], kind == 23)
    }
}

pub(super) fn retryable(e: &io::Error) -> bool {
    matches!(
        e.kind(),
        io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut | io::ErrorKind::Interrupted
    )
}

// Every complete record still carries its own length. Only the first
// record may be missing its header after a short write.
fn record_len(bytes: &[u8]) -> usize {
    5 + usize::from(u16::from_be_bytes([bytes[3], bytes[4]]))
}

// Leave any unsent suffix in bytes. A successful zero-byte write ends
// this round of I/O, whereas an explicit WriteZero is a transport error.
fn send<const ONCE: bool>(io: &mut impl Write, bytes: &mut &[u8], head: &mut usize) -> Result<()> {
    while !bytes.is_empty() {
        if *head == 0 {
            *head = record_len(bytes);
        }
        let (sent, offered) = if *head == bytes.len() {
            let n = io.write_vectored(&[io::IoSlice::new(bytes)])?;
            *head = head.saturating_sub(n);
            (n, bytes.len())
        } else {
            send_batch(io, bytes, head)?
        };
        if sent == 0 {
            break;
        }
        if sent > offered {
            // The transport cannot tell us which bytes were sent. Discard
            // only the offered batch to avoid replaying it.
            *bytes = &bytes[offered..];
            *head = 0;
            return Err(io::Error::other(format!(
                "illegal write_vectored return value ({sent} > {offered})"
            )));
        }
        *bytes = &bytes[sent..];
        if ONCE {
            break;
        }
    }
    Ok(())
}

// Keep the same record boundaries for transports whose default
// write_vectored only sends the first slice. Refill the 64-slice window
// after every short write, including a split inside a record header.
#[inline(never)]
fn send_batch(io: &mut impl Write, bytes: &[u8], head: &mut usize) -> Result<(usize, usize)> {
    let mut batch = [io::IoSlice::new(&[]); 64];
    let (first, mut tail) = bytes.split_at(*head);
    batch[0] = io::IoSlice::new(first);
    let mut count = 1;
    while !tail.is_empty() && count < batch.len() {
        let (record, rest) = tail.split_at(record_len(tail));
        batch[count] = io::IoSlice::new(record);
        count += 1;
        tail = rest;
    }
    let offered = bytes.len() - tail.len();
    let mut pending = &mut batch[..count];
    let n = io.write_vectored(pending)?;
    if n <= offered {
        io::IoSlice::advance_slices(&mut pending, n);
        *head = pending.first().map_or(0, |slice| slice.len());
    }
    Ok((n, offered))
}

#[derive(Default)]
struct Output {
    // A queued notification waits for the next outgoing record. Unlike a
    // short write, it must not be sent by a read or a bare flush.
    update: [u8; UPDATE_LEN],
    update_pending: bool,
    bytes: Vec<u8>,
    start: usize,
    // Unsent bytes in the first record, or zero at a fresh header.
    head: usize,
}

impl Output {
    fn prefix(&self, buf: &mut [u8]) -> usize {
        if self.update_pending {
            buf[..UPDATE_LEN].copy_from_slice(&self.update);
            UPDATE_LEN
        } else {
            0
        }
    }

    fn submit(&mut self, io: &mut impl Write, records: &[u8], application: bool) -> Result<()> {
        self.update_pending = false;
        // A previous poll may have read data or sent a prefix without
        // draining the queue. Never send new records ahead of that tail.
        if !self.bytes.is_empty() {
            if self.start != 0 {
                self.bytes.copy_within(self.start.., 0);
                self.bytes.truncate(self.remaining());
                self.start = 0;
            }
            self.bytes.extend_from_slice(records);
            return Ok(());
        }
        // Once sealed, application plaintext has been accepted even if the
        // transport fails. Retry only the unsent ciphertext on the next I/O.
        let mut left = records;
        if let Err(e) = send::<false>(io, &mut left, &mut self.head) {
            if !application && !retryable(&e) {
                return Err(e);
            }
            self.bytes.extend_from_slice(left);
            if e.kind() != io::ErrorKind::WouldBlock {
                return Ok(());
            }
            if left.len() == records.len() {
                return if application { Err(e) } else { Ok(()) };
            }
        } else if !left.is_empty() {
            if !application {
                return Err(io::ErrorKind::WriteZero.into());
            }
            self.bytes.extend_from_slice(left);
        }
        if application {
            // Like the write itself, a transport flush cannot take back
            // accepted bytes. An explicit flush retries and reports errors.
            let _ = io.flush();
        }
        Ok(())
    }

    fn remaining(&self) -> usize {
        self.bytes.len() - self.start
    }

    // A terminal error permits one best-effort write and a flush. Keep
    // the unsent suffix for subsequent explicit I/O and preserve the error.
    fn last_write(&mut self, io: &mut impl Write) {
        if !self.bytes.is_empty() {
            let _ = self.send_queued::<true>(io);
        }
        let _ = io.flush();
    }

    fn send_queued<const ONCE: bool>(&mut self, io: &mut impl Write) -> Result<()> {
        let mut left = &self.bytes[self.start..];
        let result = send::<ONCE>(io, &mut left, &mut self.head);
        if left.is_empty() {
            self.bytes.clear();
            self.start = 0;
        } else {
            self.start = self.bytes.len() - left.len();
        }
        result
    }

    fn drain(&mut self, io: &mut impl Write) -> Result<()> {
        self.send_queued::<false>(io)?;
        if !self.bytes.is_empty() {
            return Err(io::ErrorKind::WriteZero.into());
        }
        Ok(())
    }
}

pub(super) struct Negotiated {
    pub suite: u16,
    pub group: u16,
    pub resumed: bool,
    pub retried: bool,
    pub alpn: Option<hello::ProtocolId>,
    pub tickets: Option<Arc<sessions::Host>>,
}

// Both buffered states expose application data. A close notification
// following plaintext only becomes EOF after the last byte is consumed.
#[derive(Clone, Copy, PartialEq, Eq)]
enum ReadState {
    Buffered,
    Final,
    Open,
    Closed,
}
impl ReadState {
    fn buffered(self) -> bool {
        matches!(self, Self::Buffered | Self::Final)
    }
}

pub struct Stream<S> {
    wire: Wire<S>,
    channel: Channel,
    params: Negotiated,
    clock: Option<Clock>,
    alpn: hello::Protocols,
    post: Vec<u8>,
    output: Output,
    updates: u8,
    state: ReadState,
    failure: Option<alert::Terminal>,
    renegotiation: bool,
}
impl<S> Stream<S> {
    #[cold]
    pub(super) fn seal_pending(&mut self, pending: &Pending) -> Result<()> {
        let buf = &mut self.output.bytes;
        // An authenticated Finished may still have an unsent suffix.
        let mut end = buf.len();
        buf.resize(end + pending.len + MAX_OVERHEAD * pending.records, 0);
        for data in pending.first.iter().chain(&pending.rest) {
            for part in data.chunks(MAX) {
                end += dispatch!(&mut self.channel, k, k.tx.seal(23, part, &mut buf[end..]))
                    .map_err(|_| invalid("record encryption failed"))?
                    .len();
            }
        }
        buf.truncate(end);
        Ok(())
    }

    // Transfer the negotiated stream from a borrowed socket to the owned
    // socket, including any application records read with Finished.
    pub(super) fn with_io<T>(self, io: T) -> Stream<T> {
        Stream {
            wire: self.wire.with_io(io),
            channel: self.channel,
            params: self.params,
            clock: self.clock,
            alpn: self.alpn,
            post: self.post,
            output: self.output,
            updates: self.updates,
            state: self.state,
            failure: self.failure,
            renegotiation: self.renegotiation,
        }
    }

    pub(super) fn new(
        wire: Wire<S>,
        channel: Channel,
        client: &Client<'_>,
        params: Negotiated,
    ) -> Self {
        Self {
            failure: None,
            state: if wire.pending.is_empty() {
                ReadState::Open
            } else {
                ReadState::Buffered
            },
            wire,
            channel,
            alpn: if params.alpn.is_some() {
                client.alpn.clone()
            } else {
                hello::Protocols::default()
            },
            params,
            clock: client.clock.cloned(),
            post: Vec::new(),
            output: Output::default(),
            updates: 0,
            renegotiation: false,
        }
    }
    #[cfg(test)]
    pub(super) fn transport_mut(&mut self) -> &mut S {
        &mut self.wire.io
    }
    pub(crate) fn transport(&self) -> &S {
        &self.wire.io
    }
    pub fn is_tls12(&self) -> bool {
        dispatch!(&self.channel, k, k.app.is_none())
    }
    pub fn suite(&self) -> u16 {
        self.params.suite
    }
    pub fn group(&self) -> u16 {
        self.params.group
    }
    pub fn resumed(&self) -> bool {
        self.params.resumed
    }
    pub fn retried(&self) -> bool {
        self.params.retried
    }
    pub fn alpn(&self) -> Option<&[u8]> {
        self.alpn.get(self.params.alpn)
    }
    fn live(&self) -> Result<()> {
        if let Some(failure) = &self.failure {
            return Err(failure.error());
        }
        Ok(())
    }
}
impl<S: Read + Write> Stream<S> {
    // Once the peer is authenticated, the first transport poll belongs to
    // the handshake. Any bytes it cannot send are ordinary stream output.
    // Send from the stack on success and preserve the first record boundary
    // if the socket stops inside the compatibility CCS or Finished.
    pub(super) fn finish(
        mut self,
        records: &[u8],
        prior_write: bool,
        mut prepared: Prepared,
        pending: &mut Option<Prepared>,
    ) -> Result<Self> {
        let (result, wrote) = if prepared.plaintext.is_empty() {
            let mut left = records;
            let result = send::<false>(&mut self.wire.io, &mut left, &mut self.output.head);
            if !left.is_empty() {
                // Leave room for a small application record accepted during
                // the stall. The normal, fully written path allocates nothing.
                self.output
                    .bytes
                    .reserve_exact(left.len() + MAX_OVERHEAD + 1);
                self.output.bytes.extend_from_slice(left);
            }
            (result, left.len() != records.len())
        } else {
            // Authentication releases buffered plaintext into this flight.
            // Send it in the same poll, retaining only unsent ciphertext.
            let data = std::mem::take(&mut prepared.plaintext);
            self.output
                .bytes
                .reserve_exact(records.len() + data.len + MAX_OVERHEAD * data.records);
            self.output.bytes.extend_from_slice(records);
            self.seal_pending(&data)?;
            drop(data);
            let before = self.output.remaining();
            let result = self.output.send_queued::<false>(&mut self.wire.io);
            (result, self.output.remaining() != before)
        };
        let result = match result {
            Ok(()) => self.wire.io.flush(),
            Err(e) if e.kind() == io::ErrorKind::WouldBlock => {
                if prior_write || wrote {
                    self.wire.io.flush()
                } else {
                    let progress = self.wire.read_progress;
                    match self.poll_reply() {
                        Err(err) if progress && err.kind() == io::ErrorKind::WouldBlock => Ok(()),
                        other => other.map(|_| ()),
                    }
                }
            }
            Err(e) => Err(e),
        };
        if let Err(e) = result {
            return self.pause_ready(prepared, pending, e);
        }
        self.resume_ready(prepared, pending)
    }

    pub(super) fn resume_ready(
        mut self,
        prepared: Prepared,
        pending: &mut Option<Prepared>,
    ) -> Result<Self> {
        // connect() must finish sending before it returns. For open() the
        // caller's read/write/flush handles the next poll with normal limits.
        if prepared.mode == wire::HandshakeIo::Immediate
            && let Err(e) = self.drain_pending()
        {
            return self.pause_ready(prepared, pending, e);
        }
        Ok(self)
    }

    #[cold]
    fn pause_ready(
        self,
        mut prepared: Prepared,
        pending: &mut Option<Prepared>,
        e: io::Error,
    ) -> Result<Self> {
        let saved = Some(self.with_io(()));
        match &mut prepared.paused {
            Some(handshake::Paused::Ready(slot)) => **slot = saved,
            _ => prepared.paused = Some(handshake::Paused::Ready(Box::new(saved))),
        }
        *pending = Some(prepared);
        Err(e)
    }

    pub(super) fn drain_pending(&mut self) -> Result<()> {
        if !self.output.bytes.is_empty() {
            self.output.drain(&mut self.wire.io)?;
            self.wire.io.flush()?;
        }
        Ok(())
    }

    // One blocked write may still make progress in the opposite direction.
    // Retry an interrupted read, but never wait here for a second fragment.
    fn poll_reply(&mut self) -> Result<bool> {
        self.wire.read_progress = false;
        match self.read_input(&mut [], Input::Poll) {
            Ok(_) => Ok(self.wire.read_progress || self.state != ReadState::Open),
            Err(e) if self.wire.read_progress && e.kind() == io::ErrorKind::WouldBlock => Ok(true),
            Err(e) => Err(e),
        }
    }

    // Complete one round of prior I/O. A short write is progress even
    // when the next write blocks. Only poll input after zero bytes sent.
    #[inline(never)]
    fn complete_pending(&mut self) -> Result<bool> {
        let before = self.output.remaining();
        match self.output.send_queued::<false>(&mut self.wire.io) {
            Ok(()) => {
                self.wire.io.flush()?;
                Ok(self.output.remaining() != before)
            }
            Err(e) if e.kind() == io::ErrorKind::WouldBlock => {
                if self.output.remaining() != before {
                    return self.wire.io.flush().map(|_| true);
                }
                if self.state != ReadState::Open {
                    return Err(e);
                }
                match self.poll_reply() {
                    Err(read) if read.kind() == io::ErrorKind::WouldBlock => Err(e),
                    result => result,
                }
            }
            Err(e) => Err(e),
        }
    }

    fn post_handshake(&mut self) -> Result<()> {
        while !self.wire.pending.is_empty() || !self.post.is_empty() {
            let tls12 = self.is_tls12();
            let msg = self
                .wire
                .next_message(Some(self.channel.rx()), &mut self.post, false)?;
            if tls12 {
                // Refuse server-initiated renegotiation. Match the reference
                // limit of one HelloRequest for an established connection.
                if msg[0] != 0 {
                    parse::misplaced(msg, true)?;
                    return Err(alert::fixed!(
                        "received unexpected message: got Handshake when expecting ApplicationData",
                        10,
                    ));
                }
                if self.renegotiation {
                    return Err(invalid("peer misbehaved: TooManyRenegotiationRequests"));
                }
                deadlib_log::warn!(target: "rustls::common_state", "Sending warning alert NoRenegotiation");
                self.renegotiation = true;
                self.post.clear();
                self.channel
                    .write(&mut self.wire.io, 21, &[1, 100], &mut self.output)?;
                // Do not start another input poll inside record processing.
                self.drain_pending()?;
                self.wire.io.flush()?;
                continue;
            }
            let body = &msg[4..];
            match msg[0] {
                4 => {
                    let parsed = parse::ticket(body)?;
                    // Even a disabled session store must report an unavailable
                    // custom clock when processing a NewSessionTicket.
                    if let Some(host) = &self.params.tickets {
                        let issued = current_time(self.clock.as_ref())?;
                        let key = dispatch!(&self.channel, k, k.ticket(parsed.nonce))?;
                        host.ticket(|cache| cache.insert(parsed, key, issued, self.params.suite));
                    } else if self.clock.is_some() {
                        current_time(self.clock.as_ref())?;
                    }
                }
                24 => {
                    let request = parse::key_update(body)?;
                    if !self.wire.pending.is_empty() {
                        return Err(alert::fixed!(
                            "peer misbehaved: KeyEpochWithPendingFragment",
                            10,
                        ));
                    }
                    if self.updates == 32 {
                        return Err(invalid("peer misbehaved: TooManyKeyUpdateRequests"));
                    }
                    if request > 1 {
                        return Err(alert::fixed!(
                            "received corrupt message of type InvalidKeyUpdate",
                            47,
                        ));
                    }
                    self.updates += 1;
                    self.channel.key_update(request == 1, &mut self.output)?;
                }
                ty => {
                    parse::misplaced(msg, false)?;
                    return Err(alert::unexpected_handshake(
                        ty,
                        "NewSessionTicket or KeyUpdate",
                    ));
                }
            }
            self.post.clear();
        }
        Ok(())
    }
    fn receive(&mut self, out: &mut [u8]) -> Result<usize> {
        if self.state == ReadState::Closed {
            return Ok(0);
        }
        self.next_plaintext()?;
        if self.state == ReadState::Closed {
            return Ok(0);
        }
        self.state = ReadState::Buffered;
        if self.wire.has_unread() {
            self.collect_buffered()?;
        }
        Ok(self.take_plaintext(out))
    }

    fn next_plaintext(&mut self) -> Result<()> {
        if !self.post.is_empty() {
            self.post_handshake()?;
        }
        while self.wire.pending.is_empty() {
            match self
                .wire
                .record(Some(self.channel.rx()), wire::Phase::Application)?
            {
                23 => self.updates = 0,
                22 => {
                    if self.wire.pending.is_empty() {
                        return Err(invalid("empty handshake record"));
                    }
                    self.post_handshake()?;
                }
                21 => {
                    self.state = ReadState::Closed;
                    return Ok(());
                }
                _ => return Err(invalid("unexpected record type")),
            }
        }
        Ok(())
    }

    // Process the entire transport read before returning any plaintext.
    // Append each authenticated range over the space left by record framing.
    #[inline(never)]
    fn collect_buffered(&mut self) -> Result<()> {
        let mut ready = std::mem::take(&mut self.wire.pending);
        let mode = std::mem::replace(&mut self.wire.input, Input::Buffered);
        while self.wire.has_unread() {
            if let Err(e) = self.next_plaintext() {
                if self.wire.input == Input::Exhausted {
                    break;
                }
                self.wire.input = mode;
                // A transport failure sending a protocol reply must not
                // discard plaintext already authenticated in this read.
                self.wire.pending = ready;
                return Err(e);
            }
            if self.state == ReadState::Closed {
                self.state = ReadState::Final;
                break;
            }
            let part = std::mem::take(&mut self.wire.pending);
            debug_assert!(ready.end <= part.start);
            let end = ready.end + part.len();
            self.wire.buf.copy_within(part, ready.end);
            ready.end = end;
        }
        self.wire.input = mode;
        self.wire.pending = ready;
        Ok(())
    }

    #[inline]
    fn take_plaintext(&mut self, out: &mut [u8]) -> usize {
        if out.is_empty() {
            return 0;
        }
        let pending = &mut self.wire.pending;
        let n = out.len().min(pending.len());
        out[..n].copy_from_slice(&self.wire.buf[pending.start..pending.start + n]);
        pending.start += n;
        if self.wire.pending.is_empty() {
            self.state = if self.state == ReadState::Final {
                ReadState::Closed
            } else {
                ReadState::Open
            };
        }
        n
    }

    fn read_input(&mut self, out: &mut [u8], mode: Input) -> Result<usize> {
        if let Some(failure) = &self.failure {
            self.wire.poll_failed()?;
            self.output.last_write(&mut self.wire.io);
            return Err(failure.error());
        }
        self.wire.input = mode;
        if self.state == ReadState::Open
            && self.post.is_empty()
            && let Err(err) = self.wire.begin_record()
        {
            return self.read_error(out.is_empty(), err);
        }
        match self.receive(out) {
            Ok(n) => Ok(n),
            Err(err) => self.read_error(out.is_empty(), err),
        }
    }

    // A round with no progress can end on either side of the transport.
    // Only a zero-byte read establishes EOF, even if a later write stalls.
    fn no_plaintext(&self, empty: bool) -> Result<usize> {
        if empty {
            return Ok(0);
        }
        if !self.wire.seen_eof {
            return Err(io::ErrorKind::WouldBlock.into());
        }
        const MESSAGE: &str = concat!(
            "peer closed connection without sending TLS close_notify: ",
            "https://docs.rs/rustls/latest/rustls/manual/_03_howto/index.html#unexpected-eof"
        );
        Err(io::Error::new(io::ErrorKind::UnexpectedEof, MESSAGE))
    }

    // A fatal reply follows all previously accepted data, including any
    // pending key update. Only bytes left by the first write need storage.
    #[cold]
    fn fail(&mut self, err: &io::Error) {
        // Keep already authenticated plaintext readable on subsequent calls.
        self.failure = Some(alert::Terminal::remember(err));
        let out = &mut self.output;
        let io = &mut self.wire.io;
        if let Some(code) = alert::reply(err) {
            let mut buf = [0; UPDATE_LEN + MAX_OVERHEAD + 2];
            let start = out.prefix(&mut buf);
            if let Ok(frame) = dispatch!(
                &mut self.channel,
                k,
                k.tx.seal(21, &[2, code], &mut buf[start..])
            ) {
                let end = start + frame.len();
                out.update_pending = false;
                let mut left = &buf[..end];
                if out.bytes.is_empty() {
                    let _ = send::<true>(io, &mut left, &mut out.head);
                    out.bytes.extend_from_slice(left);
                    let _ = io.flush();
                    return;
                }
                out.bytes.extend_from_slice(left);
            }
        }
        out.last_write(io);
    }

    fn read_error(&mut self, empty: bool, err: io::Error) -> Result<usize> {
        match self.wire.input {
            // A socket error affects only this call. Retain any partial
            // record and let the next operation poll the transport again.
            Input::Error => Err(err),
            Input::Eof => self.no_plaintext(empty),
            _ => {
                if !retryable(&err) {
                    self.fail(&err);
                }
                Err(err)
            }
        }
    }

    #[inline(never)]
    fn read_transport(&mut self, out: &mut [u8]) -> Result<usize> {
        if !self.output.bytes.is_empty() {
            self.complete_pending()?;
            while self.state == ReadState::Open && !self.output.bytes.is_empty() {
                if !self.complete_pending()? {
                    return self.no_plaintext(out.is_empty());
                }
            }
            if self.state.buffered() {
                return Ok(self.take_plaintext(out));
            }
        }
        self.read_input(out, Input::Read)
    }
}
impl<S: Read + Write> Read for Stream<S> {
    #[inline(always)]
    fn read(&mut self, out: &mut [u8]) -> Result<usize> {
        // Buffered plaintext takes precedence even if output is blocked.
        if self.state.buffered() {
            return Ok(self.take_plaintext(out));
        }
        self.read_transport(out)
    }
}
impl<S: Read + Write> Write for Stream<S> {
    fn write(&mut self, msg: &[u8]) -> Result<usize> {
        if !self.output.bytes.is_empty() {
            self.complete_pending()?;
        }
        self.live()?;
        let backlog = self.output.remaining();
        let queued = if self.output.update_pending {
            UPDATE_LEN
        } else {
            0
        };
        let n = msg.len().min(WRITE_LIMIT.saturating_sub(backlog + queued));
        if n == 0 && queued == 0 {
            if backlog != 0 {
                let _ = self.complete_pending();
            } else if self.state == ReadState::Open {
                let _ = self.poll_reply();
            }
            return Ok(0);
        }
        match self
            .channel
            .write(&mut self.wire.io, 23, &msg[..n], &mut self.output)
        {
            Ok(()) => {
                if backlog != 0 {
                    let _ = self.complete_pending();
                }
            }
            Err(e) if e.kind() == io::ErrorKind::WouldBlock => {
                // The caller's plaintext has already been accepted. Keep
                // the ciphertext queued regardless of the read result.
                if self.state == ReadState::Open {
                    let _ = self.poll_reply();
                }
            }
            Err(e) => {
                self.failure = Some(alert::Terminal::remember(&e));
                return Err(e);
            }
        }
        Ok(n)
    }
    fn flush(&mut self) -> Result<()> {
        if !self.output.bytes.is_empty() {
            self.complete_pending()?;
            while !self.output.bytes.is_empty() {
                match self.output.drain(&mut self.wire.io) {
                    Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                    result => result?,
                }
            }
        }
        self.wire.io.flush()?;
        self.live()
    }
}
