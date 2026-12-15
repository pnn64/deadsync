//! Blocking record input. One read may finish several records, or only
//! part of a header. Keep unread bytes intact across key changes.
use super::super::record::MAX_PAYLOAD;
use super::*;
use std::ops::Range;

pub(super) const MAX: usize = 16384;
const INITIAL: usize = 4096;
const HEADER: usize = 5;
const HANDSHAKE_LIMIT: usize = u16::MAX as usize;
const LIMIT: usize = MAX + 24 + HEADER;
const WIRE_LIMIT: usize = MAX_PAYLOAD + HEADER;
pub(super) const CCS: &[u8] = &[20, 3, 3, 0, 1, 1];

#[derive(Clone, Copy)]
pub(super) enum Phase {
    Handshake { allow_ccs: bool, partial: bool },
    ChangeCipher,
    Application,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Epoch {
    InitialOrTls12,
    FirstTls13,
    ProtectedTls13,
}

#[cold]
fn invalid_type() -> io::Error {
    alert::fixed!("received corrupt message of type InvalidContentType", 50)
}

fn check_prefix(h: &[u8]) -> Result<()> {
    if !matches!(h[0], 20..=24) {
        return Err(invalid_type());
    }
    if h.len() >= 3 && h[1] != 3 {
        return Err(alert::fixed!(
            "received corrupt message of type UnknownProtocolVersion",
            50,
        ));
    }
    Ok(())
}

// A read can fail in the transport or in TLS processing. Track the source
// without wrapping io::Error or losing a transport-specific error code.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Input {
    Read,
    Poll,
    // Plaintext at the front of the buffer must stay intact while
    // processing any further records from the same transport read.
    Buffered,
    Exhausted,
    Eof,
    Error,
}

pub(super) struct Wire<S> {
    pub io: S,
    pub(super) read_progress: bool,
    pub(super) seen_eof: bool,
    pub(super) input: Input,
    pub buf: Vec<u8>,
    unread: Range<usize>,
    // Logical read window, independent of allocated space.
    window: u16,
    pub pending: Range<usize>,
    alerts: alert::Alerts,
    epoch: Epoch,
    // Wire bytes retained for one run of fragmented handshake messages.
    joined: u16,
    // Remaining wire bytes while streaming a large cleartext handshake.
    plain_left: u16,
    checked_tail: bool,
    ccs: u8,
    empty: u8,
}
impl<S> Wire<S> {
    pub(super) fn transport_failure(&self) -> bool {
        matches!(self.input, Input::Error | Input::Eof)
    }

    pub(super) fn with_io<T>(self, io: T) -> Wire<T> {
        Wire {
            io,
            read_progress: self.read_progress,
            seen_eof: self.seen_eof,
            input: self.input,
            buf: self.buf,
            unread: self.unread,
            window: self.window,
            pending: self.pending,
            alerts: self.alerts,
            epoch: self.epoch,
            joined: self.joined,
            plain_left: self.plain_left,
            checked_tail: self.checked_tail,
            ccs: self.ccs,
            empty: self.empty,
        }
    }
}

impl<S: Read> Wire<S> {
    pub fn new(io: S) -> Self {
        Self {
            buf: vec![0; INITIAL],
            ..Self::empty(io)
        }
    }
    pub(super) fn empty(io: S) -> Self {
        Self {
            io,
            read_progress: false,
            seen_eof: false,
            input: Input::Read,
            buf: Vec::new(),
            unread: 0..0,
            window: INITIAL as u16,
            pending: 0..0,
            alerts: alert::Alerts::default(),
            epoch: Epoch::InitialOrTls12,
            joined: 0,
            plain_left: 0,
            checked_tail: false,
            ccs: 0,
            empty: 0,
        }
    }
    pub fn select_tls13(&mut self) {
        self.epoch = Epoch::FirstTls13;
    }

    // Before entering the record decoder, try the first transport read
    // directly when the buffer is empty. Start at 4 KiB
    // even if an earlier record needed more storage.
    #[inline]
    pub(super) fn begin_record(&mut self) -> Result<()> {
        if self.unread.is_empty() && self.pending.is_empty() {
            self.unread = 0..0;
            self.window = INITIAL as u16;
            if self.buf.len() < INITIAL {
                self.buf.resize(INITIAL, 0);
            }
            self.read_chunk(INITIAL)?;
        }
        Ok(())
    }

    #[inline(always)]
    fn read_chunk(&mut self, end: usize) -> Result<()> {
        loop {
            match self.io.read(&mut self.buf[self.unread.end..end]) {
                Ok(0) => {
                    self.input = Input::Eof;
                    self.seen_eof = true;
                    return Err(io::ErrorKind::UnexpectedEof.into());
                }
                Ok(got) => {
                    self.read_progress = true;
                    self.unread.end += got;
                    return Ok(());
                }
                Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                Err(e) => {
                    self.input = Input::Error;
                    return Err(e);
                }
            }
        }
    }

    pub(super) fn has_unread(&self) -> bool {
        !self.unread.is_empty()
    }

    #[inline]
    fn fill(&mut self, n: usize, phase: Phase) -> Result<()> {
        if self.unread.len() >= n {
            return Ok(());
        }
        self.read_more(n, phase)
    }

    // After a protocol failure, a read still polls the socket once. Keep
    // the same bounded input window but never decode any further records.
    pub(super) fn poll_failed(&mut self) -> Result<()> {
        if self.unread.len() >= WIRE_LIMIT {
            return Err(HandshakeLimit::Buffer.into());
        }
        self.input = Input::Read;
        match self.read_application(0) {
            Err(e) if self.input == Input::Eof || e.kind() == io::ErrorKind::WouldBlock => Ok(()),
            result => result,
        }
    }

    // A partial record preserves the previous window and always leaves
    // room for another 4 KiB up to the wire limit. This controls how many
    // adjacent records can become visible in one application read.
    fn read_application(&mut self, needed: usize) -> Result<()> {
        let used = self.unread.len();
        let window = if used == 0 {
            INITIAL
        } else {
            usize::from(self.window).max(used + INITIAL).min(WIRE_LIMIT)
        };
        self.window = window as u16;
        if self.unread.start + window > self.buf.len() {
            self.buf.copy_within(self.unread.clone(), 0);
            self.unread = 0..used;
            if window > self.buf.len() {
                // Reserve once for the known record, keeping the allocation
                // for future reads without exposing it all to the transport.
                let cap = window.max(needed).next_power_of_two().min(WIRE_LIMIT);
                self.buf.reserve_exact(cap - self.buf.len());
                self.buf.resize(cap, 0);
            }
        }
        self.read_chunk(self.unread.start + window)
    }

    fn read_more(&mut self, n: usize, phase: Phase) -> Result<()> {
        // The reference reader retains whole records until it can discard
        // the last pending handshake. Count headers, tags and any messages
        // sharing the record, even though we compact plaintext as we go.
        let budget = if matches!(phase, Phase::Handshake { partial: true, .. }) {
            usize::from(u16::MAX - self.joined)
        } else {
            HANDSHAKE_LIMIT
        };
        if self.input == Input::Buffered {
            // Do not compact, grow or read the buffer over ready plaintext.
            if n == HEADER && !self.unread.is_empty() {
                check_prefix(&self.buf[self.unread.clone()])?;
            }
            if n > budget {
                return Err(HandshakeLimit::Buffer.into());
            }
            self.input = Input::Exhausted;
            return Err(io::ErrorKind::WouldBlock.into());
        }
        let needed = n;
        let n = n.min(budget);
        if !matches!(phase, Phase::Application) && self.unread.start + n > self.buf.len() {
            self.buf.copy_within(self.unread.clone(), 0);
            self.unread = 0..self.unread.len();
            if n > self.buf.len() {
                // Medium certificate flights need only one doubling.
                let cap = if matches!(phase, Phase::Handshake { .. }) && n <= 8192 {
                    8192
                } else {
                    LIMIT.max(n)
                };
                self.buf.reserve_exact(cap - self.buf.len());
                self.buf.resize(cap, 0);
            }
        }
        while self.unread.len() < n {
            // Reject a bad type or version as soon as the field is present,
            // even if the remaining header bytes have not arrived.
            if needed == HEADER && self.plain_left == 0 && !self.unread.is_empty() {
                check_prefix(&self.buf[self.unread.clone()])?;
            }
            if self.input == Input::Poll && self.read_progress {
                return Err(io::ErrorKind::WouldBlock.into());
            }
            if matches!(phase, Phase::Application) {
                self.read_application(n)?;
            } else {
                let end = self.buf.len().min(self.unread.start + budget);
                self.read_chunk(end)?;
            }
        }
        if needed > budget {
            if needed == HEADER && self.plain_left == 0 && !self.unread.is_empty() {
                check_prefix(&self.buf[self.unread.clone()])?;
            }
            return Err(HandshakeLimit::Buffer.into());
        }
        Ok(())
    }

    // Only consume the next record after all its predecessor's content
    // has been used. Use the plaintext offset returned by the cipher.
    pub fn record(&mut self, mut rx: Option<&mut dyn Open>, phase: Phase) -> Result<u8> {
        debug_assert!(self.pending.is_empty());
        loop {
            self.fill(HEADER, phase)?;
            let h = &self.buf[self.unread.start..];
            let size = u16::from_be_bytes([h[3], h[4]]) as usize;
            check_prefix(h)?;
            if size == 0 && h[0] != 23 {
                return Err(alert::fixed!(
                    "received corrupt message of type InvalidEmptyPayload",
                    50,
                ));
            }
            if size >= MAX_PAYLOAD {
                return Err(alert::fixed!(
                    "received corrupt message of type MessageTooLarge",
                    50,
                ));
            }
            self.fill(HEADER + size, phase)?;
            let start = self.unread.start;
            self.unread.start += HEADER + size;
            let wire = &mut self.buf[start..self.unread.start];
            if wire[0] == 20 && !matches!(phase, Phase::Handshake { partial: true, .. }) {
                if self.epoch != Epoch::InitialOrTls12
                    && matches!(
                        phase,
                        Phase::Handshake {
                            allow_ccs: true,
                            ..
                        }
                    )
                {
                    if wire[5..] != [1] {
                        return Err(alert::fixed!(
                            "peer misbehaved: IllegalMiddleboxChangeCipherSpec",
                            10,
                        ));
                    }
                    if self.ccs == 2 {
                        return Err(invalid("peer misbehaved: IllegalMiddleboxChangeCipherSpec"));
                    }
                    self.ccs += 1;
                    continue;
                }
                if wire[5..] != [1] {
                    return Err(alert::reject(
                        if wire[HEADER] == 1 {
                            r#"received corrupt message of type TrailingData("ChangeCipherSpecPayload")"#
                        } else {
                            "received corrupt message of type InvalidCcs"
                        },
                        50,
                    ));
                }
                let reason = match phase {
                    Phase::ChangeCipher => {
                        self.pending = start + HEADER..self.unread.start;
                        return Ok(20);
                    }
                    Phase::Handshake { .. } => {
                        "received unexpected message: got ChangeCipherSpec when expecting Handshake"
                    }
                    Phase::Application if self.epoch == Epoch::InitialOrTls12 => {
                        "received unexpected message: got ChangeCipherSpec when expecting ApplicationData"
                    }
                    Phase::Application => {
                        "received unexpected message: got ChangeCipherSpec when expecting ApplicationData or Handshake"
                    }
                };
                return Err(alert::reject(reason, 10));
            }
            // Some TLS 1.3 peers reject the ClientHello with a plaintext
            // alert just after ServerHello. Never allow plaintext after the
            // first authenticated record, including across key changes.
            let early_alert = wire[0] == 21
                && size <= 2
                && self.epoch == Epoch::FirstTls13
                && matches!(phase, Phase::Handshake { partial: false, .. });
            let encrypted = rx.is_some() && !early_alert;
            let (kind, offset, n) = if let Some(rx) = rx.as_mut()
                && !early_alert
            {
                let opened = rx.open(wire)?;
                if self.epoch == Epoch::FirstTls13 {
                    self.epoch = Epoch::ProtectedTls13;
                }
                opened
            } else {
                // Cleartext handshake records use the outer framing limit.
                // The cipher checks the separate authenticated plaintext limit.
                (wire[0], HEADER, size)
            };
            if kind != 22 && matches!(phase, Phase::Handshake { partial: true, .. }) {
                return Err(invalid(
                    "peer misbehaved: MessageInterleavedWithHandshakeMessage",
                ));
            }
            if !matches!(kind, 21..=23) {
                return Err(invalid_type());
            }
            if kind == 21 {
                let action = self.alerts.receive(
                    &wire[offset..offset + n],
                    self.epoch != Epoch::InitialOrTls12,
                    matches!(phase, Phase::Application),
                    encrypted,
                )?;
                self.empty = 0;
                match action {
                    alert::Action::Continue => continue,
                    alert::Action::Close => return Ok(21),
                }
            }
            if n == 0 {
                if self.empty == 32 {
                    return Err(invalid("peer misbehaved: TooManyEmptyFragments"));
                }
                self.empty += 1;
            } else {
                self.empty = 0;
            }
            if kind == 22 {
                let wire_len = (HEADER + size) as u16;
                self.joined = if matches!(phase, Phase::Handshake { partial: true, .. }) {
                    self.joined + wire_len // bounded by fill
                } else {
                    wire_len
                };
                self.checked_tail = false;
            }
            self.pending = start + offset..start + offset + n;
            return Ok(kind);
        }
    }

    fn handshake_record(
        &mut self,
        rx: &mut Option<&mut dyn Open>,
        allow_ccs: bool,
        partial: bool,
    ) -> Result<()> {
        let phase = Phase::Handshake { allow_ccs, partial };
        let kind = match rx {
            Some(rx) => self.record(Some(*rx), phase)?,
            None => self.record(None, phase)?,
        };
        if kind == 23 {
            return Err(alert::fixed!(
                "received unexpected message: got ApplicationData when expecting Handshake",
                10,
            ));
        }
        if kind != 22 || self.pending.is_empty() {
            return Err(invalid("expected handshake record"));
        }
        Ok(())
    }

    // Borrow intact messages through validation and hashing. With a
    // type filter, leave the next message pending if it does not match.
    pub(super) fn consume_handshake(
        &mut self,
        kind: Option<u8>,
        rx: Option<&mut dyn Open>,
        scratch: &mut Vec<u8>,
        consume: impl FnOnce(&[u8]) -> Result<()>,
    ) -> Result<bool> {
        scratch.clear();
        self.resume_handshake(kind, rx, scratch, consume)
    }

    // A nonempty scratch buffer already passed the optional message filter.
    // Continue its record before examining a new type byte.
    pub(super) fn resume_handshake(
        &mut self,
        kind: Option<u8>,
        mut rx: Option<&mut dyn Open>,
        scratch: &mut Vec<u8>,
        consume: impl FnOnce(&[u8]) -> Result<()>,
    ) -> Result<bool> {
        let tls13 = rx.is_some();
        if scratch.is_empty() {
            if self.pending.is_empty() {
                self.handshake_record(&mut rx, tls13, false)?;
            }
            if kind.is_some_and(|expected| self.buf[self.pending.start] != expected) {
                return Ok(false);
            }
        }
        consume(self.next_message(rx, scratch, tls13)?)?;
        Ok(true)
    }

    // After a retryable read error, scratch holds the prefix already
    // consumed. A new complete message can borrow the record directly.
    pub(super) fn next_message<'a>(
        &'a mut self,
        rx: Option<&mut dyn Open>,
        scratch: &'a mut Vec<u8>,
        allow_ccs: bool,
    ) -> Result<&'a [u8]> {
        if scratch.is_empty() && self.pending.len() >= 4 {
            let start = self.pending.start;
            let len = message_len(&self.buf[self.pending.clone()])?;
            if len <= self.pending.len() {
                self.pending.start += len;
                self.check_tail()?;
                return Ok(&self.buf[start..start + len]);
            }
        }
        // On first allocation allow for a Finished (up to SHA-384).
        // Reuse an existing buffer until the full header gives its size.
        if scratch.capacity() == 0 && (1..4).contains(&self.pending.len()) {
            scratch.reserve(4 + 48);
        }
        self.resume_message(rx, scratch, allow_ccs)?;
        Ok(scratch)
    }

    // Complete one handshake message, leaving coalesced messages in
    // the record. Never allocate from an unchecked peer-supplied u24.
    pub fn message(
        &mut self,
        rx: Option<&mut dyn Open>,
        out: &mut Vec<u8>,
        handshake: bool,
    ) -> Result<()> {
        out.clear();
        self.resume_message(rx, out, handshake)
    }

    pub(super) fn resume_message(
        &mut self,
        mut rx: Option<&mut dyn Open>,
        out: &mut Vec<u8>,
        handshake: bool,
    ) -> Result<()> {
        let mut target = if out.len() >= 4 { message_len(out)? } else { 4 };
        // A paused in-place join keeps the header in scratch and the
        // assembled body in pending. Resume before reading another record.
        if out.len() == 4 && self.buf.len() == HANDSHAKE_LIMIT && self.input != Input::Buffered {
            return self.join_large(&mut rx, out, handshake, target);
        }
        loop {
            if self.pending.is_empty() {
                if rx.is_none()
                    && self.buf.len() == INITIAL
                    && (out.is_empty() || self.plain_left != 0 || target > HANDSHAKE_LIMIT - LIMIT)
                    && self.copy_plain_record(out, &mut target, handshake)?
                {
                    if out.len() == target {
                        return Ok(());
                    }
                    continue;
                }
                self.handshake_record(&mut rx, handshake, !out.is_empty())?;
            }
            // Allocate once for the common case of an intact header.
            if out.is_empty() && self.pending.len() >= 4 {
                let header = &self.buf[self.pending.start..];
                target = message_len(header)?;
                // The ServerHello buffer later holds the signed key exchange.
                // Allow a P-384 share and RSA-2048 signature in the same allocation.
                let reserve = if header[0] == 2 {
                    target.max(384)
                } else {
                    target
                };
                if self.join_in_place(out.capacity(), target) {
                    return self.join_large(&mut rx, out, handshake, target);
                }
                out.reserve(reserve);
            }
            let n = self.pending.len().min(target - out.len());
            out.extend_from_slice(&self.buf[self.pending.start..self.pending.start + n]);
            self.pending.start += n;
            if out.len() == 4 {
                target = message_len(out)?;
                if self.join_in_place(out.capacity(), target) {
                    return self.join_large(&mut rx, out, handshake, target);
                }
                out.reserve(target - 4);
            }
            if out.len() == target {
                return self.check_tail();
            }
        }
    }

    // Before encryption we can stream a record straight through the small
    // receive buffer if any coalesced tail also fits there.
    // Leave all other framing to record().
    fn copy_plain_record(
        &mut self,
        out: &mut Vec<u8>,
        target: &mut usize,
        allow_ccs: bool,
    ) -> Result<bool> {
        if self.plain_left == 0 {
            let first = out.is_empty();
            let phase = Phase::Handshake {
                allow_ccs,
                partial: !first,
            };
            self.fill(HEADER, phase)?;
            let h = &self.buf[self.unread.start..];
            let size = usize::from(u16::from_be_bytes([h[3], h[4]]));
            if h[0] != 22 || h[1] != 3 || !(4..MAX_PAYLOAD).contains(&size) {
                return Ok(false);
            }
            if first {
                self.fill(HEADER + 4, phase)?;
                let header = &self.buf[self.unread.start + HEADER..];
                let Ok(len) = message_len(header) else {
                    return Ok(false);
                };
                if len == size && size + HEADER <= INITIAL {
                    // One complete cleartext message. No pending tail or
                    // change of read keys can occur inside this record.
                    let kind = header[0];
                    self.fill(HEADER + size, phase)?;
                    if kind == 2 {
                        out.reserve(len.max(384));
                    }
                    let start = self.unread.start + HEADER;
                    out.extend_from_slice(&self.buf[start..start + size]);
                    self.unread.start = start + size;
                    self.empty = 0;
                    self.joined = (HEADER + size) as u16;
                    self.checked_tail = false;
                    *target = size;
                    return Ok(true);
                }
                if size + HEADER <= INITIAL || (len != size && len <= HANDSHAKE_LIMIT - LIMIT) {
                    return Ok(false);
                }
                *target = len;
                out.reserve_exact(len.min(HANDSHAKE_LIMIT));
                // Keep the header in scratch even if the body read pauses.
                out.extend_from_slice(&header[..4]);
                self.unread.start += HEADER + 4;
                self.joined = (HEADER + 4) as u16;
                self.plain_left = (size - 4) as u16;
            } else {
                if size + HEADER <= INITIAL || size > *target - out.len() + self.buf.len() {
                    return Ok(false);
                }
                self.joined += HEADER as u16;
                self.unread.start += HEADER;
                self.plain_left = size as u16;
            }
            self.empty = 0;
            self.checked_tail = false;
        }
        let phase = Phase::Handshake {
            allow_ccs,
            partial: true,
        };
        while self.plain_left != 0 {
            let remaining = *target - out.len();
            if remaining == 0 {
                // Buffer the suffix before exposing the first message so that
                // malformed headers still take precedence over decoding.
                let n = usize::from(self.plain_left);
                self.fill(n, phase)?;
                self.pending = self.unread.start..self.unread.start + n;
                self.unread.start += n;
                self.joined += self.plain_left;
                self.plain_left = 0;
                self.check_tail()?;
                break;
            }
            let n = usize::from(self.plain_left).min(remaining);
            if self.unread.is_empty() {
                self.fill(n.min(self.buf.len()), phase)?;
            }
            let n = n.min(self.unread.len());
            let end = self.unread.start + n;
            out.extend_from_slice(&self.buf[self.unread.start..end]);
            self.unread.start = end;
            self.plain_left -= n as u16;
            self.joined += n as u16;
        }
        Ok(true)
    }

    // Reuse a large existing destination. Otherwise use the receive buffer
    // when keeping both allocations would exceed the handshake budget.
    fn join_in_place(&self, capacity: usize, target: usize) -> bool {
        // An in-place join would overwrite earlier application records.
        self.input != Input::Buffered
            && target + self.buf.len() > HANDSHAKE_LIMIT
            && capacity < target
    }

    #[inline(never)]
    fn join_large(
        &mut self,
        rx: &mut Option<&mut dyn Open>,
        out: &mut Vec<u8>,
        handshake: bool,
        target: usize,
    ) -> Result<()> {
        // A split header or a paused read leaves only the header in out.
        let mut used = out.len();
        debug_assert!(used == 0 || used == 4);
        self.buf.reserve_exact(HANDSHAKE_LIMIT - self.buf.len());
        self.buf.resize(HANDSHAKE_LIMIT, 0);
        self.buf[..used].copy_from_slice(out);

        // Pack the message at the front. After the first fragment each
        // new record starts at or before joined, so fill's remaining wire
        // budget fits without compacting over the assembled prefix.
        loop {
            let n = self.pending.len().min(target - used);
            if self.pending.start != used {
                self.buf
                    .copy_within(self.pending.start..self.pending.start + n, used);
            }
            self.pending.start += n;
            used += n;
            if used == target {
                self.check_tail()?;
                break;
            }
            if self.unread.start > usize::from(self.joined) {
                self.buf.copy_within(self.unread.clone(), used);
                self.unread = used..used + self.unread.len();
            }
            if let Err(err) = self.handshake_record(rx, handshake, true) {
                if self.transport_failure() || super::stream::retryable(&err) {
                    // Preserve a partial next record in place. The nonempty
                    // header makes the stream resume handshake processing.
                    if out.is_empty() {
                        out.extend_from_slice(&self.buf[..4]);
                    }
                    self.pending = 4..used;
                }
                return Err(err);
            }
        }

        // Transfer the message allocation. Keep plaintext from this record
        // separate from wire bytes read ahead across a possible key change.
        let pending = self.pending.len();
        let unread = self.unread.len();
        out.clear();
        out.reserve_exact(pending + unread);
        out.extend_from_slice(&self.buf[self.pending.clone()]);
        out.extend_from_slice(&self.buf[self.unread.clone()]);
        self.pending = 0..pending;
        self.unread = pending..pending + unread;
        self.buf.truncate(used);
        std::mem::swap(out, &mut self.buf);
        Ok(())
    }

    // Framing errors in any complete header in this record take precedence
    // over decoding the first message. Scan coalesced headers only once.
    fn check_tail(&mut self) -> Result<()> {
        if self.pending.len() >= 4 && !self.checked_tail {
            self.checked_tail = true;
            let mut tail = &self.buf[self.pending.clone()];
            while tail.len() >= 4 {
                let Some(rest) = tail.get(message_len(tail)?..) else {
                    break;
                };
                tail = rest;
            }
        }
        Ok(())
    }

    #[cfg(test)]
    pub fn change_cipher(&mut self, scratch: &mut Vec<u8>) -> Result<()> {
        scratch.clear();
        self.resume_change_cipher(scratch)
    }

    pub(super) fn resume_change_cipher(&mut self, scratch: &mut Vec<u8>) -> Result<()> {
        if scratch.is_empty() && self.pending.is_empty() {
            match self.record(None, Phase::ChangeCipher)? {
                20 => {
                    // record already checked both the value and length.
                    self.pending.start = self.pending.end;
                    return Ok(());
                }
                23 => {
                    return Err(alert::fixed!(
                        "received unexpected message: got ApplicationData when expecting ChangeCipherSpec",
                        10,
                    ));
                }
                _ => (),
            }
        }
        // The previous record may contain more than one message. Complete
        // a fragmented handshake before checking its type, just as when
        // it starts in a separate record. Never change keys on this path.
        self.resume_handshake(None, None, scratch, |msg| parse::misplaced(msg, true))?;
        Err(alert::fixed!(
            "received unexpected message: got Handshake when expecting ChangeCipherSpec",
            10,
        ))
    }

    pub fn aligned(&self) -> Result<()> {
        if self.pending.is_empty() {
            Ok(())
        } else {
            Err(alert::fixed!(
                "peer misbehaved: KeyEpochWithPendingFragment",
                10,
            ))
        }
    }
}

// Lookahead can reject the fast path before the record is complete.
// Keep the reason on the stack until the normal reader confirms the
// failure, so an incomplete record can still report EOF or WouldBlock.
enum HandshakeLimit {
    Payload,
    Buffer,
}

impl HandshakeLimit {
    fn reason(&self) -> &'static str {
        match self {
            Self::Payload => "received corrupt message of type HandshakePayloadTooLarge",
            Self::Buffer => "message buffer full",
        }
    }
}

impl std::fmt::Display for HandshakeLimit {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.reason())
    }
}

impl std::fmt::Debug for HandshakeLimit {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        std::fmt::Debug::fmt(self.reason(), f)
    }
}

impl std::error::Error for HandshakeLimit {}

impl From<HandshakeLimit> for io::Error {
    #[cold]
    fn from(limit: HandshakeLimit) -> Self {
        Self::new(io::ErrorKind::InvalidData, limit)
    }
}

fn message_len(header: &[u8]) -> std::result::Result<usize, HandshakeLimit> {
    if header[1] != 0 {
        return Err(HandshakeLimit::Payload);
    }
    Ok(4 + usize::from(u16::from_be_bytes([header[2], header[3]])))
}

pub(super) trait Open {
    fn open(&mut self, wire: &mut [u8]) -> Result<(u8, usize, usize)>;
}
impl<C: Cipher> Open for Receiver<C> {
    fn open(&mut self, wire: &mut [u8]) -> Result<(u8, usize, usize)> {
        // TLS 1.2 AES-GCM carries eight additional explicit nonce bytes.
        let base = wire.as_ptr() as usize;
        let (kind, body) = self
            .open(wire)
            .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
        Ok((kind, body.as_ptr() as usize - base, body.len()))
    }
}

// One StreamOwned operation may poll twice before accepting data, once
// after buffering it, or drain all remaining output during explicit flush.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum HandshakeIo {
    Immediate,
    Prior,
    Buffered,
    Flush,
    // Internal pause, distinct from a transport returning Err(WriteZero).
    Yielded,
}

// Offset in the framed flight, including record headers and the optional
// compatibility CCS. A failed flush must never cause a second transmission.
#[derive(Default)]
pub(super) struct HandshakeWrite {
    sent: usize,
    pub(super) complete: bool,
}

impl HandshakeWrite {
    pub(super) fn send(
        &mut self,
        io: &mut impl Write,
        data: &[u8],
        retry: bool,
        prior_write: bool,
        mode: &mut HandshakeIo,
    ) -> Result<()> {
        self.send_bytes(io, data, Some(retry), prior_write, mode)
    }

    // Finished is already sealed and framed. In both paths the cursor counts
    // only accepted bytes, even when the subsequent transport flush fails.
    pub(super) fn send_finished(
        &mut self,
        io: &mut impl Write,
        data: &[u8],
        prior_write: bool,
        mode: &mut HandshakeIo,
    ) -> Result<()> {
        self.send_bytes(io, data, None, prior_write, mode)
    }

    fn send_bytes(
        &mut self,
        io: &mut impl Write,
        data: &[u8],
        hello: Option<bool>,
        prior_write: bool,
        mode: &mut HandshakeIo,
    ) -> Result<()> {
        if self.complete {
            return Ok(());
        }
        // The full TLS 1.2 client flight consists of the key exchange,
        // compatibility CCS and Finished. Preserve the three slices even
        // when a short write stops in the middle of a record header.
        let mut parts = [io::IoSlice::new(&[]); 3];
        let mut slices = &mut parts[..];
        if hello.is_none() {
            let first = HEADER + usize::from(u16::from_be_bytes([data[3], data[4]]));
            let (exchange, rest) = data.split_at(first);
            let (ccs, finished) = rest.split_at(CCS.len());
            slices[0] = io::IoSlice::new(exchange);
            slices[1] = io::IoSlice::new(ccs);
            slices[2] = io::IoSlice::new(finished);
            io::IoSlice::advance_slices(&mut slices, self.sent);
        }
        let mut skip = self.sent;
        let mut progress = prior_write;
        // Prior I/O gets two polls. Once plaintext has been accepted only
        // one further poll is allowed, even if the transport makes no progress.
        let mut retried = *mode == HandshakeIo::Buffered;
        let mut draining = false;
        let mut write = |mut bytes: &[u8]| -> Result<()> {
            let n = skip.min(bytes.len());
            skip -= n;
            bytes = &bytes[n..];
            while !bytes.is_empty() {
                let result = if hello.is_some() {
                    io.write(bytes)
                } else {
                    io.write_vectored(slices)
                };
                match result {
                    Ok(0) if !draining => {}
                    Ok(0) => return Err(io::ErrorKind::WriteZero.into()),
                    Ok(n) => {
                        if hello.is_none() {
                            io::IoSlice::advance_slices(&mut slices, n);
                        }
                        self.sent += n;
                        bytes = &bytes[n..];
                        progress = true;
                        continue;
                    }
                    Err(e) if draining && e.kind() == io::ErrorKind::Interrupted => continue,
                    Err(e) if draining => return Err(e),
                    Err(e)
                        if e.kind() == io::ErrorKind::WouldBlock
                            && progress
                            && (hello.is_some() || !retried) => {}
                    Err(e) => {
                        if e.kind() == io::ErrorKind::WouldBlock && progress {
                            io.flush()?;
                        }
                        return Err(e);
                    }
                }
                // A zero write or WouldBlock after progress ends this poll.
                io.flush()?;
                if !retried {
                    retried = true;
                    progress = false;
                } else if *mode == HandshakeIo::Flush {
                    // Drain without polling for a server response.
                    draining = true;
                } else {
                    *mode = HandshakeIo::Yielded;
                    return Err(io::ErrorKind::WriteZero.into());
                }
            }
            Ok(())
        };
        if let Some(retry) = hello {
            frame_hello(data, retry, write)?;
        } else {
            write(data)?;
        }
        self.complete = true;
        if draining {
            *mode = HandshakeIo::Yielded;
            return Err(io::ErrorKind::WriteZero.into());
        }
        io.flush()
    }
}

fn frame_hello(data: &[u8], retry: bool, mut write: impl FnMut(&[u8]) -> Result<()>) -> Result<()> {
    // One socket write for a normal ClientHello, including the compatibility
    // CCS on retry. Only unusually large cookies or tickets need more space.
    let mut scratch = [0; 2048];
    let mut prefix = if retry {
        scratch[..CCS.len()].copy_from_slice(CCS);
        CCS.len()
    } else {
        0
    };
    for part in data.chunks(MAX) {
        let n = part.len();
        let start = prefix + HEADER;
        scratch[prefix..start].copy_from_slice(&[
            22,
            3,
            if retry { 3 } else { 1 },
            (n >> 8) as u8,
            n as u8,
        ]);
        if start + n <= scratch.len() {
            scratch[start..start + n].copy_from_slice(part);
            write(&scratch[..start + n])?;
        } else {
            write(&scratch[..start])?;
            write(part)?;
        }
        prefix = 0;
    }
    Ok(())
}
