//! The worker loop: ticket, one websocket, reconnects, library sync and song
//! reports. Commands arrive on a channel; state leaves through `publish`.
use super::library;
use super::protocol_wire::{
    Hello, Incoming, LibraryUpdated, Outgoing, PROTOCOL, ServerError, Started, State,
};
use super::{Command, QueueEntry, Status, Update};
use deadlib_log::{debug, info, warn};
use deadlib_net::websocket::{self, Limits, Message, Socket};
use std::collections::HashSet;
use std::io::{self, ErrorKind};
use std::net::{TcpStream, ToSocketAddrs};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, TryRecvError};
use std::thread;
use std::time::{Duration, Instant};

/// The whole state message is one frame; a queue of a few hundred requests
/// stays far below this.
const MAX_MESSAGE_BYTES: usize = 1 << 20;
const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);
const ADDRESS_TIMEOUT: Duration = Duration::from_secs(5);
/// Read and write deadline for the TLS and websocket handshakes.
const HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(10);
const WRITE_TIMEOUT: Duration = Duration::from_secs(5);
/// How often a wait between attempts looks at the cancel flag.
const CANCEL_POLL: Duration = Duration::from_millis(100);
/// Reports kept while offline: a start and the end that followed it.
const MAX_PENDING_REPORTS: usize = 2;

/// Where to connect: the ticket call's answer, turned into a URL.
pub(super) struct Target {
    pub url: String,
    pub page_name: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum TargetError {
    BadKey,
    NoPage,
    Upgrade,
    Unreachable,
}

/// The library as it would be uploaded.
pub(super) struct LocalLibrary {
    pub json: Arc<Vec<u8>>,
    pub hash: String,
}

/// PUTs gzipped bytes to a presigned URL; returns the HTTP status.
pub(super) type Uploader = Arc<dyn Fn(&str, Vec<u8>) -> Result<u16, String> + Send + Sync>;

/// What the worker needs from the outside world. Production asks ArrowCloud
/// and the song cache; tests hand back a local URL and a fixed library.
pub(super) trait Env {
    fn target(&mut self) -> Result<Target, TargetError>;
    fn library(&mut self) -> Option<LocalLibrary>;
    fn uploader(&self) -> Uploader;
}

#[derive(Clone, Debug)]
pub(super) struct Timing {
    /// Delays between failed attempts; the last one repeats.
    pub backoff: Vec<Duration>,
    /// A socket up this long counts as healthy, so the next failure starts
    /// the backoff over.
    pub stable_after: Duration,
    pub ping_every: Duration,
    pub read_wait: Duration,
    pub link_timeout: Duration,
    pub update_timeout: Duration,
    /// Older song reports are dropped rather than delivered after an outage.
    pub report_max_age: Duration,
    pub close_wait: Duration,
}

impl Default for Timing {
    fn default() -> Self {
        Self {
            backoff: [2, 5, 15, 30, 60].map(Duration::from_secs).to_vec(),
            stable_after: Duration::from_secs(60),
            // The server closes a websocket that is idle for 10 minutes.
            ping_every: Duration::from_secs(4 * 60),
            read_wait: Duration::from_millis(50),
            link_timeout: Duration::from_secs(30),
            // The server checks large libraries before answering.
            update_timeout: Duration::from_secs(120),
            report_max_age: Duration::from_secs(120),
            close_wait: Duration::from_secs(1),
        }
    }
}

/// Publishes only changes, and forgets the queue whenever the socket isn't
/// linked, so the caller never shows a stale one.
struct Publisher<'a> {
    publish: &'a mut dyn FnMut(Update),
    status: Option<Status>,
    queue: Option<Vec<QueueEntry>>,
}

impl Publisher<'_> {
    fn status(&mut self, status: Status) {
        if self.status.as_ref() == Some(&status) {
            return;
        }
        if !matches!(status, Status::Linked { .. }) {
            self.queue = None;
        }
        self.status = Some(status.clone());
        (self.publish)(Update::Status(status));
    }

    fn requests_open(&mut self, open: bool) {
        if let Some(Status::Linked { page, .. }) = &self.status {
            let page = page.clone();
            self.status(Status::Linked {
                page,
                requests_open: open,
            });
        }
    }

    fn queue(&mut self, entries: Vec<QueueEntry>) {
        if self.queue.as_ref() == Some(&entries) {
            return;
        }
        self.queue = Some(entries.clone());
        (self.publish)(Update::Queue(entries));
    }

    fn arrived(&mut self, entries: Vec<QueueEntry>) {
        (self.publish)(Update::Arrived(entries));
    }
}

/// State kept across reconnects for the life of the worker.
#[derive(Default)]
struct Session {
    /// Song reports not yet delivered, oldest first.
    reports: Vec<(Instant, Outgoing)>,
    /// Hash the server confirmed, so a repeat check is free.
    synced_hash: Option<String>,
    /// A hash the server refused or that was over its size limit; not
    /// uploaded again by this worker.
    rejected_hash: Option<String>,
}

impl Session {
    /// A start makes every earlier report moot; an end replaces an earlier
    /// undelivered end.
    fn report(&mut self, at: Instant, message: Outgoing) {
        match message {
            Outgoing::Started { .. } => self.reports.clear(),
            _ => {
                if matches!(self.reports.last(), Some((_, Outgoing::Ended { .. }))) {
                    self.reports.pop();
                }
            }
        }
        if self.reports.len() == MAX_PENDING_REPORTS {
            self.reports.remove(0);
        }
        self.reports.push((at, message));
    }
}

enum SessionEnd {
    Cancelled,
    /// Retrying can't help; the worker stops with this status.
    Final(Status),
    /// Reconnect with a fresh ticket.
    Retry {
        up_for: Duration,
    },
}

const RETRY_NOW: SessionEnd = SessionEnd::Retry {
    up_for: Duration::ZERO,
};

fn cancelled(cancel: &AtomicBool) -> bool {
    cancel.load(Ordering::Acquire)
}

pub(super) fn run<E: Env>(
    mut env: E,
    rx: &Receiver<Command>,
    cancel: &AtomicBool,
    timing: &Timing,
    publish: &mut dyn FnMut(Update),
) {
    let mut out = Publisher {
        publish,
        status: None,
        queue: None,
    };
    let mut session = Session::default();
    let mut attempt = 0usize;
    out.status(Status::Checking);
    while !cancelled(cancel) {
        let target = env.target();
        if cancelled(cancel) {
            return;
        }
        let end = match target {
            Err(TargetError::BadKey) => SessionEnd::Final(Status::BadKey),
            Err(TargetError::NoPage) => SessionEnd::Final(Status::NotSetUp),
            Err(TargetError::Upgrade) => SessionEnd::Final(Status::Upgrade),
            Err(TargetError::Unreachable) => RETRY_NOW,
            Ok(target) => run_socket(
                &mut env,
                &target,
                rx,
                cancel,
                timing,
                &mut out,
                &mut session,
            ),
        };
        let delay = match end {
            SessionEnd::Cancelled => return,
            SessionEnd::Final(status) => {
                out.status(status);
                return;
            }
            SessionEnd::Retry { up_for } => {
                out.status(Status::Unreachable);
                if up_for >= timing.stable_after {
                    attempt = 0;
                }
                next_backoff(timing, &mut attempt)
            }
        };
        if !wait(rx, cancel, delay, &mut session) {
            return;
        }
    }
}

/// The next delay, plus up to a quarter more so many games dropped at once
/// don't all come back at the same moment.
fn next_backoff(timing: &Timing, attempt: &mut usize) -> Duration {
    let delay = timing
        .backoff
        .get(*attempt)
        .or_else(|| timing.backoff.last())
        .copied()
        .unwrap_or(Duration::from_secs(60));
    *attempt += 1;
    // 53 random bits make a uniform fraction in [0, 1).
    let fraction = (deadlib_random::random_u64() >> 11) as f64 / (1u64 << 53) as f64;
    delay + delay.mul_f64(fraction / 4.0)
}

/// Waits between attempts while still taking commands. `false` = stop.
fn wait(
    rx: &Receiver<Command>,
    cancel: &AtomicBool,
    delay: Duration,
    session: &mut Session,
) -> bool {
    let deadline = Instant::now() + delay;
    loop {
        if cancelled(cancel) {
            return false;
        }
        let left = deadline.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return true;
        }
        match rx.recv_timeout(left.min(CANCEL_POLL)) {
            Ok(command) => keep_offline(command, session),
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => return false,
        }
    }
}

/// While offline only song reports are kept; a library check happens anyway
/// after the next `hello`, and a queue change made offline must not fire
/// minutes later.
fn keep_offline(command: Command, session: &mut Session) {
    match command {
        Command::Started {
            song_id,
            chart_hash,
            at,
        } => session.report(
            at,
            Outgoing::Started {
                song_id,
                chart_hash,
            },
        ),
        Command::Ended { song_id, quit, at } => {
            session.report(at, Outgoing::Ended { song_id, quit })
        }
        Command::SetOpen(_) | Command::Remove(_) => {
            debug!("Requestline is not connected; dropped {command:?}.");
        }
        Command::SyncLibrary => {}
    }
}

/// The host and port a `ws://` or `wss://` URL names.
fn host_port(url: &str) -> io::Result<(&str, u16)> {
    let invalid = |what| io::Error::new(ErrorKind::InvalidInput, what);
    let (rest, default_port) = if let Some(rest) = url.strip_prefix("wss://") {
        (rest, 443)
    } else if let Some(rest) = url.strip_prefix("ws://") {
        (rest, 80)
    } else {
        return Err(invalid("not a websocket URL"));
    };
    let authority = rest.split(['/', '?']).next().unwrap_or(rest);
    let (host, port) = match authority.rsplit_once(':') {
        // `[::1]` alone has colons but no port.
        Some((host, port)) if !port.contains(']') => {
            (host, port.parse().map_err(|_| invalid("bad port"))?)
        }
        _ => (authority, default_port),
    };
    let host = host.trim_start_matches('[').trim_end_matches(']');
    if host.is_empty() {
        return Err(invalid("no host"));
    }
    Ok((host, port))
}

/// The HTTP status a refused upgrade answered. deadlib-net reports it as
/// text ("HTTP error: 403 Forbidden"), so it is read back from there.
fn handshake_status(error: &websocket::Error) -> Option<u16> {
    match error {
        websocket::Error::Http { status, .. } => Some(*status),
        websocket::Error::Transport(text) => {
            text.strip_prefix("HTTP error: ")?.get(..3)?.parse().ok()
        }
        _ => None,
    }
}

fn open_stream(url: &str) -> io::Result<TcpStream> {
    let (host, port) = host_port(url)?;
    let deadline = Instant::now() + CONNECT_TIMEOUT;
    let mut error = io::Error::new(ErrorKind::NotFound, "no address");
    for address in (host, port).to_socket_addrs()? {
        let left = deadline.saturating_duration_since(Instant::now());
        if left.is_zero() {
            break;
        }
        match TcpStream::connect_timeout(&address, left.min(ADDRESS_TIMEOUT)) {
            Ok(stream) => {
                stream.set_read_timeout(Some(HANDSHAKE_TIMEOUT))?;
                stream.set_write_timeout(Some(HANDSHAKE_TIMEOUT))?;
                return Ok(stream);
            }
            Err(failed) => error = failed,
        }
    }
    Err(error)
}

fn connect(url: &str, read_wait: Duration) -> Result<Socket, SessionEnd> {
    let stream = open_stream(url).map_err(|error| {
        warn!("Could not connect to Requestline: {error}");
        RETRY_NOW
    })?;
    let limits = Limits {
        frame: MAX_MESSAGE_BYTES,
        message: MAX_MESSAGE_BYTES,
    };
    let socket = match websocket::client(url, stream, limits) {
        Ok(socket) => socket,
        Err(error) => {
            return Err(match handshake_status(&error) {
                Some(403) => SessionEnd::Final(Status::NotSetUp),
                Some(426) => SessionEnd::Final(Status::Upgrade),
                // 401: the ticket was used or expired. A new one comes next.
                _ => {
                    warn!("Could not open the Requestline websocket: {error}");
                    RETRY_NOW
                }
            });
        }
    };
    // Blocking socket with a short read timeout: reads give the loop a turn
    // every `read_wait`, writes go out whole (the same for TLS).
    let stream = socket.get_ref().tcp();
    if let Err(error) = stream
        .set_read_timeout(Some(read_wait))
        .and_then(|()| stream.set_write_timeout(Some(WRITE_TIMEOUT)))
    {
        warn!("Could not set the Requestline socket timeouts: {error}");
        return Err(RETRY_NOW);
    }
    Ok(socket)
}

enum SyncState {
    Idle,
    WaitingLink {
        gz: Vec<u8>,
        hash: String,
        since: Instant,
    },
    Uploading {
        upload_id: String,
        hash: String,
        done: Receiver<Result<u16, String>>,
    },
    WaitingUpdate {
        upload_id: String,
        hash: String,
        since: Instant,
    },
}

struct Live<'a, 'p, E: Env> {
    env: &'a mut E,
    socket: Socket,
    out: &'a mut Publisher<'p>,
    timing: &'a Timing,
    session: &'a mut Session,
    page: String,
    said_hello: bool,
    server_hash: Option<String>,
    sync: SyncState,
    /// Request ids in the last queue this socket heard; `None` until the first
    /// state, which only sets the baseline so a (re)connect announces nothing.
    seen_ids: Option<HashSet<String>>,
}

fn run_socket<E: Env>(
    env: &mut E,
    target: &Target,
    rx: &Receiver<Command>,
    cancel: &AtomicBool,
    timing: &Timing,
    out: &mut Publisher<'_>,
    session: &mut Session,
) -> SessionEnd {
    let socket = match connect(&target.url, timing.read_wait) {
        Ok(socket) => socket,
        Err(end) => return end,
    };
    let connected_at = Instant::now();
    let mut live = Live {
        env,
        socket,
        out,
        timing,
        session,
        page: target.page_name.clone().unwrap_or_default(),
        said_hello: false,
        server_hash: None,
        sync: SyncState::Idle,
        seen_ids: None,
    };
    let retry = || SessionEnd::Retry {
        up_for: connected_at.elapsed(),
    };
    if live.send(&Outgoing::Hello { protocol: PROTOCOL }).is_err() {
        return retry();
    }
    let mut last_ping = Instant::now();
    loop {
        // Read everything waiting; the first empty read takes `read_wait`.
        loop {
            match read_text(&mut live.socket) {
                Ok(Some(text)) => {
                    if let Some(end) = live.handle_text(&text) {
                        live.close();
                        return end;
                    }
                }
                Ok(None) => break,
                Err(()) => {
                    debug!("Requestline websocket closed.");
                    return retry();
                }
            }
        }
        loop {
            match rx.try_recv() {
                Ok(command) => {
                    if live.handle_command(command).is_err() {
                        return retry();
                    }
                }
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => {
                    live.close();
                    return SessionEnd::Cancelled;
                }
            }
        }
        if cancelled(cancel) {
            live.close();
            return SessionEnd::Cancelled;
        }
        if live.step_sync().is_err() {
            return retry();
        }
        if last_ping.elapsed() >= timing.ping_every {
            if live.send(&Outgoing::Ping).is_err() {
                return retry();
            }
            last_ping = Instant::now();
        }
    }
}

/// `Ok(None)` = nothing waiting. `Err(())` = the socket is gone.
fn read_text(socket: &mut Socket) -> Result<Option<String>, ()> {
    match socket.read() {
        Ok(Message::Text(text)) => Ok(Some(text.to_owned())),
        Ok(Message::Close(_)) => Err(()),
        // Queues the automatic pong; flushing sends it now.
        Ok(Message::Ping(_)) => socket.flush().map(|()| Some(String::new())).map_err(|_| ()),
        Ok(_) => Ok(Some(String::new())),
        Err(websocket::Error::Io(error))
            if matches!(error.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut) =>
        {
            Ok(None)
        }
        Err(websocket::Error::ConnectionClosed | websocket::Error::AlreadyClosed) => Err(()),
        Err(error) => {
            debug!("Requestline websocket read failed: {error}");
            Err(())
        }
    }
}

impl<E: Env> Live<'_, '_, E> {
    fn send(&mut self, message: &Outgoing) -> Result<(), ()> {
        self.socket
            .send_text(&message.to_text())
            .map_err(|error| warn!("Could not send to Requestline: {error}"))
    }

    /// Sends a close frame and waits briefly for the server's answer, so the
    /// page sees the game leave right away.
    fn close(&mut self) {
        if self.socket.close().is_err() {
            return;
        }
        let deadline = Instant::now() + self.timing.close_wait;
        while Instant::now() < deadline {
            match self.socket.read() {
                Ok(_) => {}
                Err(websocket::Error::Io(error))
                    if matches!(error.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut) => {}
                Err(_) => break,
            }
        }
    }

    /// `Some(end)` when the server said this connection should stop.
    fn handle_text(&mut self, text: &str) -> Option<SessionEnd> {
        if text.is_empty() {
            return None;
        }
        let Some(message) = Incoming::parse(text) else {
            debug!("Ignored an unreadable Requestline message.");
            return None;
        };
        match message {
            Incoming::Hello(hello) => return self.on_hello(hello),
            Incoming::State(state) => self.on_state(state),
            Incoming::Pong | Incoming::Unknown => {}
            Incoming::LibraryUpload(link) => {
                self.on_upload_link(link.upload_id, &link.url, link.max_bytes);
            }
            Incoming::LibraryUpdated(updated) => self.on_library_updated(&updated),
            Incoming::Started(started) => log_started(started),
            Incoming::Error(error) => return self.on_error(error),
        }
        None
    }

    fn on_hello(&mut self, hello: Hello) -> Option<SessionEnd> {
        if let Some(page) = hello.page_name {
            self.page = page;
        }
        self.said_hello = true;
        self.server_hash = hello.library_hash;
        self.out.status(Status::Linked {
            page: self.page.clone(),
            requests_open: false,
        });
        info!("Requestline connected to /{}.", self.page);
        if self.deliver_reports().is_err() || self.start_sync().is_err() {
            return Some(RETRY_NOW);
        }
        None
    }

    fn on_state(&mut self, state: State) {
        debug!(
            "Requestline requests {} (closed by {}).",
            if state.open { "open" } else { "closed" },
            state.closed_by.as_deref().unwrap_or("nobody")
        );
        self.out.requests_open(state.open);
        let arrived = self.note_arrivals(&state.queue);
        self.out.queue(state.queue);
        if !arrived.is_empty() {
            self.out.arrived(arrived);
        }
    }

    fn on_error(&mut self, error: ServerError) -> Option<SessionEnd> {
        let message = error.message.unwrap_or_default();
        match error.code.as_str() {
            "unsupported-protocol" => {
                warn!("Requestline no longer speaks this protocol: {message}");
                return Some(SessionEnd::Final(Status::Upgrade));
            }
            "library-rejected" => self.on_library_rejected(error.upload_id.as_deref(), &message),
            code => warn!(
                "Requestline error {code} ({}) for {}: {message}",
                error.reason.as_deref().unwrap_or("-"),
                error.for_type.as_deref().unwrap_or("-")
            ),
        }
        None
    }

    fn handle_command(&mut self, command: Command) -> Result<(), ()> {
        match command {
            Command::SyncLibrary => {
                if self.said_hello {
                    self.start_sync()?;
                }
            }
            Command::Started { .. } | Command::Ended { .. } => {
                keep_offline(command, self.session);
                if self.said_hello {
                    self.deliver_reports()?;
                }
            }
            Command::SetOpen(open) if self.said_hello => {
                info!(
                    "Requestline requests set {}.",
                    if open { "open" } else { "closed" }
                );
                self.send(&Outgoing::SetOpen { open })?;
            }
            Command::Remove(id) if self.said_hello => {
                info!("Requestline request {id} removed.");
                self.send(&Outgoing::Remove { id })?;
            }
            Command::SetOpen(_) | Command::Remove(_) => {
                debug!("Requestline is not linked yet; dropped {command:?}.");
            }
        }
        Ok(())
    }

    /// Requests not seen in any queue since linking are new. A request a quit
    /// song put back in line was seen before, so it isn't.
    fn note_arrivals(&mut self, queue: &[QueueEntry]) -> Vec<QueueEntry> {
        let ids = queue.iter().map(|entry| entry.id.clone());
        let Some(seen) = &mut self.seen_ids else {
            self.seen_ids = Some(ids.collect());
            return Vec::new();
        };
        let arrived: Vec<QueueEntry> = queue
            .iter()
            .filter(|entry| !seen.contains(&entry.id))
            .cloned()
            .collect();
        seen.extend(ids);
        arrived
    }

    fn deliver_reports(&mut self) -> Result<(), ()> {
        for (at, message) in std::mem::take(&mut self.session.reports) {
            if at.elapsed() > self.timing.report_max_age {
                debug!("Dropped an old Requestline report: {message:?}.");
                continue;
            }
            self.send(&message)?;
        }
        Ok(())
    }

    /// Starts a library sync when the local library differs from the server's.
    fn start_sync(&mut self) -> Result<(), ()> {
        if !matches!(self.sync, SyncState::Idle) {
            return Ok(());
        }
        let Some(local) = self.env.library() else {
            debug!("No songs loaded yet; skipped the Requestline library sync.");
            return Ok(());
        };
        if self.server_hash.as_deref() == Some(local.hash.as_str())
            || self.session.synced_hash.as_deref() == Some(local.hash.as_str())
        {
            info!("Requestline library is up to date.");
            return Ok(());
        }
        if self.session.rejected_hash.as_deref() == Some(local.hash.as_str()) {
            debug!("Requestline refused this library already; not uploading it again.");
            return Ok(());
        }
        let gz = match library::gzip(&local.json) {
            Ok(gz) => gz,
            Err(error) => {
                warn!("Could not gzip the Requestline library: {error}");
                return Ok(());
            }
        };
        self.send(&Outgoing::LibraryUpload)?;
        self.sync = SyncState::WaitingLink {
            gz,
            hash: local.hash,
            since: Instant::now(),
        };
        Ok(())
    }

    fn on_upload_link(&mut self, upload_id: String, url: &str, max_bytes: Option<usize>) {
        if !matches!(self.sync, SyncState::WaitingLink { .. }) {
            debug!("Ignored a Requestline upload link nobody asked for.");
            return;
        }
        let SyncState::WaitingLink { gz, hash, .. } =
            std::mem::replace(&mut self.sync, SyncState::Idle)
        else {
            return;
        };
        if let Some(max) = max_bytes
            && gz.len() > max
        {
            warn!(
                "Requestline library is {} bytes gzipped, over the {max} byte limit.",
                gz.len()
            );
            self.session.rejected_hash = Some(hash);
            return;
        }
        let (done_tx, done) = mpsc::channel();
        let uploader = self.env.uploader();
        let url = url.to_owned();
        // A separate thread so the socket keeps being read during the PUT.
        let spawned = thread::Builder::new()
            .name("requestline-upload".into())
            .spawn(move || {
                let _ = done_tx.send(uploader(&url, gz));
            });
        match spawned {
            Ok(_) => {
                self.sync = SyncState::Uploading {
                    upload_id,
                    hash,
                    done,
                };
            }
            Err(error) => warn!("Could not start the Requestline library upload: {error}"),
        }
    }

    fn step_sync(&mut self) -> Result<(), ()> {
        match &self.sync {
            SyncState::Idle => {}
            SyncState::WaitingLink { since, .. } => {
                if since.elapsed() > self.timing.link_timeout {
                    warn!("Requestline sent no upload link; trying again later.");
                    self.sync = SyncState::Idle;
                }
            }
            SyncState::Uploading { done, .. } => {
                let result = match done.try_recv() {
                    Ok(result) => result,
                    Err(TryRecvError::Empty) => return Ok(()),
                    Err(TryRecvError::Disconnected) => Err("upload thread ended".to_owned()),
                };
                let SyncState::Uploading {
                    upload_id, hash, ..
                } = std::mem::replace(&mut self.sync, SyncState::Idle)
                else {
                    return Ok(());
                };
                match result {
                    Ok(200..=299) => {
                        self.send(&Outgoing::LibraryUploaded {
                            upload_id: upload_id.clone(),
                            hash: hash.clone(),
                        })?;
                        self.sync = SyncState::WaitingUpdate {
                            upload_id,
                            hash,
                            since: Instant::now(),
                        };
                    }
                    Ok(403) => warn!("Requestline upload link expired; trying again later."),
                    Ok(status) => warn!("Requestline library upload answered {status}."),
                    Err(error) => warn!("Requestline library upload failed: {error}"),
                }
            }
            SyncState::WaitingUpdate { since, .. } => {
                if since.elapsed() > self.timing.update_timeout {
                    warn!("Requestline didn't confirm the library; trying again later.");
                    self.sync = SyncState::Idle;
                }
            }
        }
        Ok(())
    }

    fn on_library_updated(&mut self, updated: &LibraryUpdated) {
        let SyncState::WaitingUpdate {
            upload_id, hash, ..
        } = &self.sync
        else {
            debug!(
                "Requestline library was updated elsewhere ({} songs).",
                updated.song_count
            );
            return;
        };
        // `version` is the upload id of the sync it confirms.
        if updated
            .version
            .as_ref()
            .is_some_and(|version| version != upload_id)
        {
            debug!("Requestline library was updated by another sync.");
            return;
        }
        info!(
            "Requestline library synced: {} songs in {} packs ({} skipped).",
            updated.song_count, updated.pack_count, updated.skipped
        );
        self.session.synced_hash = Some(hash.clone());
        self.server_hash = Some(hash.clone());
        self.sync = SyncState::Idle;
    }

    fn on_library_rejected(&mut self, upload_id: Option<&str>, message: &str) {
        warn!("Requestline rejected the library: {message}");
        let hash = match &self.sync {
            SyncState::WaitingUpdate {
                upload_id: ours,
                hash,
                ..
            }
            | SyncState::Uploading {
                upload_id: ours,
                hash,
                ..
            } if upload_id.is_none_or(|id| id == ours) => hash.clone(),
            _ => return,
        };
        self.session.rejected_hash = Some(hash);
        self.sync = SyncState::Idle;
    }
}

fn log_started(started: Started) {
    let song_id = started.song_id.unwrap_or_default();
    match started.removed {
        Some(removed) => info!(
            "Requestline took {} off the queue for {}.",
            removed.title.as_deref().unwrap_or(&song_id),
            removed.name.as_deref().unwrap_or("someone")
        ),
        None => info!("Requestline had no request for {song_id}."),
    }
    if started.repeat {
        debug!("Requestline already had the start of {song_id}.");
    }
}

#[cfg(test)]
#[path = "connection_tests.rs"]
mod tests;
