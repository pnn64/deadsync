use super::*;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpListener;
use std::sync::Mutex;
use std::sync::mpsc::Sender;

const HELLO_NULL: &str = r#"{"type":"hello","protocol":1,"role":"game","userId":"u","pageName":"Wafles","isOwner":true,"libraryHash":null}"#;
const STATE_OPEN: &str = r#"{"type":"state","open":true,"closedBy":null,"gameConnected":true,"queue":[],"nowPlaying":null,"rules":{}}"#;

struct TestEnv {
    target: Result<String, TargetError>,
    library: Option<(Vec<u8>, String)>,
    puts: Sender<(String, Vec<u8>)>,
}

impl Env for TestEnv {
    fn target(&mut self) -> Result<Target, TargetError> {
        self.target.clone().map(|url| Target {
            url,
            page_name: Some("Wafles".into()),
        })
    }

    fn library(&mut self) -> Option<LocalLibrary> {
        self.library.as_ref().map(|(json, hash)| LocalLibrary {
            json: Arc::new(json.clone()),
            hash: hash.clone(),
        })
    }

    fn uploader(&self) -> Uploader {
        let puts = Mutex::new(self.puts.clone());
        Arc::new(move |url: &str, bytes: Vec<u8>| {
            let _ = puts.lock().unwrap().send((url.to_owned(), bytes));
            Ok(200)
        })
    }
}

fn fast() -> Timing {
    Timing {
        backoff: vec![Duration::from_millis(100)],
        read_wait: Duration::from_millis(10),
        close_wait: Duration::from_millis(200),
        report_max_age: Duration::from_secs(10),
        ..Timing::default()
    }
}

/// An instant `secs` in the past.
fn ago(secs: u64) -> Instant {
    Instant::now()
        .checked_sub(Duration::from_secs(secs))
        .expect("the clock reaches back this far")
}

struct Worker {
    commands: Sender<Command>,
    cancel: Arc<AtomicBool>,
    updates: Receiver<Update>,
    puts: Receiver<(String, Vec<u8>)>,
    thread: thread::JoinHandle<()>,
}

impl Worker {
    fn start(target: Result<String, TargetError>, library: Option<(Vec<u8>, String)>) -> Self {
        let (commands, rx) = mpsc::channel();
        let (update_tx, updates) = mpsc::channel();
        let (puts_tx, puts) = mpsc::channel();
        let cancel = Arc::new(AtomicBool::new(false));
        let worker_cancel = Arc::clone(&cancel);
        let env = TestEnv {
            target,
            library,
            puts: puts_tx,
        };
        let thread = thread::spawn(move || {
            run(env, &rx, &worker_cancel, &fast(), &mut |update| {
                let _ = update_tx.send(update);
            });
        });
        Self {
            commands,
            cancel,
            updates,
            puts,
            thread,
        }
    }

    fn send(&self, command: Command) {
        self.commands.send(command).unwrap();
    }

    fn started(&self, song_id: &str, at: Instant) {
        self.send(Command::Started {
            song_id: song_id.into(),
            chart_hash: "dddddddddddddddd".into(),
            at,
        });
    }

    fn ended(&self, song_id: &str, at: Instant) {
        self.send(Command::Ended {
            song_id: song_id.into(),
            quit: false,
            at,
        });
    }

    fn wait_for(&self, want: &Status) {
        loop {
            match self.updates.recv_timeout(Duration::from_secs(5)) {
                Ok(Update::Status(status)) if &status == want => return,
                Ok(_) => {}
                Err(error) => panic!("no {want:?} status: {error}"),
            }
        }
    }

    /// Every update up to and including the first that matches.
    fn collect_until(&self, done: impl Fn(&Update) -> bool) -> Vec<Update> {
        let mut updates = Vec::new();
        loop {
            let update = self.updates.recv_timeout(Duration::from_secs(5)).unwrap();
            let last = done(&update);
            updates.push(update);
            if last {
                return updates;
            }
        }
    }

    /// Stops the worker and returns every update it published since the
    /// last one read.
    fn stop(self) -> Vec<Update> {
        self.cancel.store(true, Ordering::Release);
        self.thread.join().unwrap();
        self.updates.try_iter().collect()
    }
}

fn linked(requests_open: bool) -> Status {
    Status::Linked {
        page: "Wafles".into(),
        requests_open,
    }
}

/// The server end of one connection: a strict loopback peer, so the tests
/// exercise the real HTTP upgrade and the game's frame masking.
struct ServerSocket(TcpStream);

impl ServerSocket {
    fn accept(tcp: TcpStream) -> Self {
        let headers: Vec<String> = BufReader::new(&tcp)
            .lines()
            .map(Result::unwrap)
            .take_while(|line| !line.is_empty())
            .collect();
        assert!(headers[0].starts_with("GET /ws"), "{}", headers[0]);
        let nonce = headers
            .iter()
            .find_map(|line| line.strip_prefix("Sec-WebSocket-Key: "))
            .unwrap();
        let key = websocket::accept_key(nonce.as_bytes().try_into().unwrap());
        let mut tcp = tcp;
        write!(
            tcp,
            "HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Accept: {}\r\n\r\n",
            std::str::from_utf8(&key).unwrap()
        )
        .unwrap();
        Self(tcp)
    }

    /// The next frame's opcode byte and unmasked payload, or `None` once the
    /// game hangs up.
    fn frame(&mut self) -> Option<(u8, Vec<u8>)> {
        let mut head = [0; 2];
        self.0.read_exact(&mut head).ok()?;
        assert_ne!(head[1] & 0x80, 0, "the game masks its frames");
        let len = match head[1] & 0x7f {
            126 => {
                let mut len = [0; 2];
                self.0.read_exact(&mut len).unwrap();
                usize::from(u16::from_be_bytes(len))
            }
            127 => {
                let mut len = [0; 8];
                self.0.read_exact(&mut len).unwrap();
                usize::try_from(u64::from_be_bytes(len)).unwrap()
            }
            len => usize::from(len),
        };
        let mut mask = [0; 4];
        self.0.read_exact(&mut mask).unwrap();
        let mut payload = vec![0; len];
        self.0.read_exact(&mut payload).unwrap();
        for (i, byte) in payload.iter_mut().enumerate() {
            *byte ^= mask[i % 4];
        }
        Some((head[0], payload))
    }

    fn send_frame(&mut self, opcode: u8, payload: &[u8]) {
        let mut frame = vec![opcode];
        match payload.len() {
            len @ 0..126 => frame.push(len as u8),
            len @ 126..65536 => {
                frame.push(126);
                frame.extend_from_slice(&(len as u16).to_be_bytes());
            }
            len => {
                frame.push(127);
                frame.extend_from_slice(&(len as u64).to_be_bytes());
            }
        }
        frame.extend_from_slice(payload);
        self.0.write_all(&frame).unwrap();
    }

    fn close(&mut self) {
        self.send_frame(0x88, &[]);
    }
}

struct Server {
    listener: TcpListener,
}

impl Server {
    fn new() -> (Self, String) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("ws://{}/ws", listener.local_addr().unwrap());
        (Self { listener }, url)
    }

    fn accept(&self) -> ServerSocket {
        let (stream, _) = self.listener.accept().unwrap();
        stream
            .set_read_timeout(Some(Duration::from_secs(5)))
            .unwrap();
        ServerSocket::accept(stream)
    }

    /// Accepts and reads the game's hello, then says hello back.
    fn link(&self, hello: &str) -> ServerSocket {
        let mut socket = self.accept();
        assert_eq!(recv(&mut socket), r#"{"type":"hello","protocol":1}"#);
        send(&mut socket, hello);
        socket
    }
}

/// The game's next text message.
fn recv(socket: &mut ServerSocket) -> String {
    loop {
        let (opcode, payload) = socket.frame().expect("the game hung up");
        assert_ne!(opcode, 0x88, "the game closed");
        if opcode == 0x81 {
            return String::from_utf8(payload).unwrap();
        }
    }
}

/// A message's `type`, which the game always writes first.
fn kind(message: &str) -> &str {
    let rest = message.strip_prefix(r#"{"type":""#).unwrap();
    &rest[..rest.find('"').unwrap()]
}

fn send(socket: &mut ServerSocket, text: &str) {
    socket.send_frame(0x81, text.as_bytes());
}

fn state(ids: &[&str]) -> String {
    let entries: Vec<String> = ids
        .iter()
        .map(|id| format!(r#"{{"id":"{id}","songId":"p/{id}","title":"{id}","name":"n"}}"#))
        .collect();
    format!(
        r#"{{"type":"state","open":true,"queue":[{}]}}"#,
        entries.join(",")
    )
}

fn ids(entries: &[QueueEntry]) -> Vec<&str> {
    entries.iter().map(|entry| entry.id.as_str()).collect()
}

/// Queue and arrival updates in order, as `("queue" | "arrived", ids)`.
fn queue_events(updates: &[Update]) -> Vec<(&'static str, Vec<&str>)> {
    updates
        .iter()
        .filter_map(|update| match update {
            Update::Queue(entries) => Some(("queue", ids(entries))),
            Update::Arrived(entries) => Some(("arrived", ids(entries))),
            Update::Status(_) => None,
        })
        .collect()
}

#[test]
fn only_requests_that_arrive_while_connected_are_new() {
    let (server, url) = Server::new();
    let worker = Worker::start(Ok(url), None);

    let mut socket = server.link(HELLO_NULL);
    // What was already queued when the game connected is not news. Two
    // arrive, then one leaves and comes back (a quit song puts it back in
    // line): only the two arrivals, once.
    send(&mut socket, &state(&["r1"]));
    send(&mut socket, &state(&["r1", "r2", "r3"]));
    send(&mut socket, &state(&["r2", "r3"]));
    send(&mut socket, &state(&["r1", "r2", "r3"]));
    drop(socket);
    let updates = worker.collect_until(|update| update == &Update::Status(Status::Unreachable));
    assert_eq!(
        queue_events(&updates),
        [
            ("queue", vec!["r1"]),
            ("queue", vec!["r1", "r2", "r3"]),
            ("arrived", vec!["r2", "r3"]),
            ("queue", vec!["r2", "r3"]),
            ("queue", vec!["r1", "r2", "r3"]),
        ]
    );

    // Reconnect: the first state is a new baseline, even with r4 in it.
    let mut again = server.link(HELLO_NULL);
    send(&mut again, &state(&["r2", "r3", "r4"]));
    send(&mut again, &state(&["r2", "r3", "r4", "r5"]));
    let updates = worker.collect_until(|update| matches!(update, Update::Arrived(_)));
    assert_eq!(
        queue_events(&updates),
        [
            ("queue", vec!["r2", "r3", "r4"]),
            ("queue", vec!["r2", "r3", "r4", "r5"]),
            ("arrived", vec!["r5"]),
        ]
    );
    worker.stop();
}

#[test]
fn queue_follows_state_and_is_dropped_with_the_link() {
    let (server, url) = Server::new();
    let worker = Worker::start(Ok(url), None);
    let mut socket = server.link(HELLO_NULL);
    send(&mut socket, &state(&["r1", "r2"]));
    // Same queue, requests closed: only the status changes.
    send(
        &mut socket,
        &state(&["r1", "r2"]).replace(r#""open":true"#, r#""open":false"#),
    );
    send(
        &mut socket,
        &state(&["r2"]).replace(r#""open":true"#, r#""open":false"#),
    );
    drop(socket);
    let updates = worker.collect_until(|update| update == &Update::Status(Status::Unreachable));
    assert_eq!(
        queue_events(&updates),
        [("queue", vec!["r1", "r2"]), ("queue", vec!["r2"])]
    );
    let statuses: Vec<&Status> = updates
        .iter()
        .filter_map(|update| match update {
            Update::Status(status) => Some(status),
            _ => None,
        })
        .collect();
    // Every status but Linked tells the caller to forget the queue.
    assert_eq!(
        statuses,
        [
            &Status::Checking,
            &linked(false),
            &linked(true),
            &linked(false),
            &Status::Unreachable,
        ]
    );
    worker.stop();
}

#[test]
fn queue_actions_are_sent_once_linked() {
    let (server, url) = Server::new();
    let worker = Worker::start(Ok(url), None);
    let mut socket = server.link(HELLO_NULL);
    send(&mut socket, STATE_OPEN);
    worker.wait_for(&linked(true));
    worker.send(Command::SetOpen(false));
    worker.send(Command::Remove("r1".into()));
    assert_eq!(recv(&mut socket), r#"{"type":"set-open","open":false}"#);
    assert_eq!(recv(&mut socket), r#"{"type":"remove","id":"r1"}"#);
    worker.stop();
}

#[test]
fn hello_state_started_and_reconnect() {
    let (server, url) = Server::new();
    let worker = Worker::start(Ok(url), None);

    let mut socket = server.link(HELLO_NULL);
    send(&mut socket, STATE_OPEN);
    worker.wait_for(&linked(true));

    worker.send(Command::Started {
        song_id: "altruism2/Bounce Back".into(),
        chart_hash: "5d8c5de5bce738f4".into(),
        at: Instant::now(),
    });
    assert_eq!(
        recv(&mut socket),
        r#"{"type":"started","songId":"altruism2/Bounce Back","chartHash":"5d8c5de5bce738f4"}"#
    );

    // A clean close is retried like any other.
    socket.close();
    drop(socket);
    server.link(HELLO_NULL);
    worker.wait_for(&linked(false));
    worker.stop();
}

#[test]
fn reports_made_offline_are_sent_after_hello_unless_old() {
    let (server, url) = Server::new();
    let worker = Worker::start(Ok(url), None);

    // Queued before the server even says hello; the old start is dropped.
    worker.started("P/Old", ago(60));
    worker.ended("P/Old", Instant::now());
    let mut socket = server.link(HELLO_NULL);
    assert_eq!(recv(&mut socket), r#"{"type":"ended","songId":"P/Old"}"#);

    // A start and its end while down: both, in order, after the next hello.
    drop(socket);
    worker.wait_for(&Status::Unreachable);
    worker.started("P/Offline", Instant::now());
    worker.ended("P/Offline", Instant::now());
    let mut again = server.link(HELLO_NULL);
    assert_eq!(kind(&recv(&mut again)), "started");
    assert_eq!(recv(&mut again), r#"{"type":"ended","songId":"P/Offline"}"#);

    // An old end alone is dropped too.
    drop(again);
    worker.wait_for(&Status::Unreachable);
    worker.ended("P/Stale", ago(60));
    let mut third = server.link(HELLO_NULL);
    worker.wait_for(&linked(false));
    worker.started("P/Marker", Instant::now());
    assert!(recv(&mut third).contains(r#""songId":"P/Marker""#));
    worker.stop();
}

#[test]
fn a_new_start_supersedes_undelivered_reports() {
    let mut session = Session::default();
    let start = |song: &str| Outgoing::Started {
        song_id: song.into(),
        chart_hash: "aa".into(),
    };
    let end = |song: &str| Outgoing::Ended {
        song_id: song.into(),
        quit: false,
    };
    let now = Instant::now();
    session.report(now, start("A"));
    session.report(now, end("A"));
    assert_eq!(session.reports.len(), 2);
    session.report(now, start("B"));
    session.report(now, end("B"));
    session.report(now, end("C"));
    let messages: Vec<&Outgoing> = session.reports.iter().map(|(_, message)| message).collect();
    assert_eq!(messages, [&start("B"), &end("C")]);
}

#[test]
fn library_syncs_when_the_hash_differs() {
    let json = br#"{"format":1,"songs":[]}"#.to_vec();
    let (server, url) = Server::new();
    let worker = Worker::start(Ok(url), Some((json.clone(), "sha256:abc".into())));

    let mut socket = server
        .link(r#"{"type":"hello","protocol":1,"pageName":"Wafles","libraryHash":"sha256:old"}"#);
    assert_eq!(recv(&mut socket), r#"{"type":"library-upload"}"#);
    send(
        &mut socket,
        r#"{"type":"library-upload","uploadId":"u1","url":"http://127.0.0.1:9/put","expiresIn":300,"maxBytes":10485760}"#,
    );
    let (put_url, body) = worker.puts.recv_timeout(Duration::from_secs(5)).unwrap();
    assert_eq!(put_url, "http://127.0.0.1:9/put");
    assert_eq!(
        deadlib_compress::gzip::decompress_prefix(&body, json.len()),
        Ok((json, body.len()))
    );
    assert_eq!(
        recv(&mut socket),
        r#"{"type":"library-uploaded","uploadId":"u1","hash":"sha256:abc"}"#
    );
    send(
        &mut socket,
        r#"{"type":"library-updated","version":"u1","songCount":0,"packCount":0,"chartCount":0,"skipped":0}"#,
    );

    // A later check with the same library uploads nothing.
    worker.send(Command::SyncLibrary);
    worker.started("P/Marker", Instant::now());
    assert_eq!(kind(&recv(&mut socket)), "started");
    worker.stop();
}

#[test]
fn same_library_hash_sends_no_upload() {
    let (server, url) = Server::new();
    let worker = Worker::start(Ok(url), Some((b"{}".to_vec(), "sha256:same".into())));
    let mut socket = server
        .link(r#"{"type":"hello","protocol":1,"pageName":"Wafles","libraryHash":"sha256:same"}"#);
    worker.started("P/Marker", Instant::now());
    // The first frame after hello is the start, not a library-upload.
    assert_eq!(kind(&recv(&mut socket)), "started");
    assert!(worker.puts.try_recv().is_err());
    worker.stop();
}

#[test]
fn oversized_library_is_not_offered_again() {
    let (server, url) = Server::new();
    let worker = Worker::start(Ok(url), Some((vec![b' '; 4096], "sha256:big".into())));
    let mut socket = server.link(HELLO_NULL);
    assert_eq!(recv(&mut socket), r#"{"type":"library-upload"}"#);
    send(
        &mut socket,
        r#"{"type":"library-upload","uploadId":"u1","url":"http://127.0.0.1:9/put","maxBytes":8}"#,
    );
    worker.send(Command::SyncLibrary);
    worker.started("P/Marker", Instant::now());
    assert_eq!(kind(&recv(&mut socket)), "started");
    assert!(worker.puts.try_recv().is_err());
    worker.stop();
}

#[test]
fn unsupported_protocol_stops_with_upgrade() {
    let (server, url) = Server::new();
    let worker = Worker::start(Ok(url), None);
    let mut socket = server.accept();
    recv(&mut socket);
    send(
        &mut socket,
        r#"{"type":"error","code":"unsupported-protocol","message":"old","supported":[2]}"#,
    );
    worker.wait_for(&Status::Upgrade);
    worker.thread.join().unwrap();
}

#[test]
fn refusals_stop_the_worker_with_a_final_status() {
    for (error, want) in [
        (TargetError::BadKey, Status::BadKey),
        (TargetError::NoPage, Status::NotSetUp),
        (TargetError::Upgrade, Status::Upgrade),
    ] {
        let worker = Worker::start(Err(error), None);
        worker.wait_for(&want);
        worker.thread.join().unwrap();
    }
    for (answer, want) in [
        ("403 Forbidden", Status::NotSetUp),
        ("426 Upgrade Required", Status::Upgrade),
    ] {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("ws://{}/ws", listener.local_addr().unwrap());
        let worker = Worker::start(Ok(url), None);
        let (mut stream, _) = listener.accept().unwrap();
        let mut request = [0; 1024];
        let _ = stream.read(&mut request).unwrap();
        write!(stream, "HTTP/1.1 {answer}\r\nContent-Length: 0\r\n\r\n").unwrap();
        worker.wait_for(&want);
        worker.thread.join().unwrap();
    }
}

#[test]
fn cancel_stops_a_worker_waiting_to_retry() {
    let worker = Worker::start(Err(TargetError::Unreachable), None);
    worker.wait_for(&Status::Unreachable);
    let cancelled_at = Instant::now();
    worker.stop();
    assert!(cancelled_at.elapsed() < Duration::from_secs(1));
}

#[test]
fn backoff_grows_with_bounded_jitter() {
    let timing = Timing {
        backoff: [2, 5].map(Duration::from_secs).to_vec(),
        ..Timing::default()
    };
    let mut attempt = 0;
    for base in [2, 5, 5] {
        let base = Duration::from_secs(base);
        let delay = next_backoff(&timing, &mut attempt);
        assert!(delay >= base && delay <= base.mul_f64(1.25), "{delay:?}");
    }
    assert_eq!(attempt, 3);
}

#[test]
fn shutdown_sends_a_close_frame() {
    let (server, url) = Server::new();
    let worker = Worker::start(Ok(url), None);
    let mut socket = server.link(HELLO_NULL);
    worker.wait_for(&linked(false));
    worker.cancel.store(true, Ordering::Release);
    let mut closed = false;
    for _ in 0..10 {
        match socket.frame() {
            Some((0x88, _)) | None => {
                closed = true;
                break;
            }
            Some(_) => {}
        }
    }
    assert!(closed);
    worker.thread.join().unwrap();
}
