//! App-lifetime Requestline connection, independent of screen transitions.
use deadsync_chart::SongData;
use deadsync_config::requestline::RequestlineSide;
use deadsync_gameplay::GameplayInputPlayerSide;
use deadsync_online::lobby_selection::song_path;
use deadsync_online::requestline::{self, Command, QueueEntry, QueueSnapshot, Status, Update};
use deadsync_profile::{PlayerSide, compat as profile};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread::JoinHandle;
use std::time::Instant;

/// More unread new requests than this means nobody is reading; keep the newest.
const MAX_ARRIVED: usize = 64;

type Runner = fn(&str, &Receiver<Command>, &AtomicBool, &mut dyn FnMut(Update));

fn run_live(
    api_key: &str,
    commands: &Receiver<Command>,
    cancel: &AtomicBool,
    publish: &mut dyn FnMut(Update),
) {
    requestline::run(api_key, commands, cancel, publish);
}

/// One wanted connection. Commands queue here even before its worker starts,
/// so a song start made while an old worker is still exiting isn't lost.
struct Session {
    api_key: String,
    commands: Sender<Command>,
    inbox: Option<Receiver<Command>>,
}

struct Worker {
    cancel: Arc<AtomicBool>,
    updates: Receiver<Update>,
    thread: JoinHandle<()>,
}

pub(crate) struct Runtime {
    /// The running worker. It may be cancelled and still exiting.
    worker: Option<Worker>,
    /// What the worker should be connected with; `None` when off.
    session: Option<Session>,
    /// A key that ended in a final status, kept until the settings change so
    /// returning to song select doesn't ask again.
    refused: Option<(String, Status)>,
    status: Status,
    queue: Option<Arc<QueueSnapshot>>,
    generation: u64,
    arrived: Vec<QueueEntry>,
    /// The song reported as started and not yet ended.
    playing: Option<String>,
    run: Runner,
}

impl Default for Runtime {
    fn default() -> Self {
        Self {
            worker: None,
            session: None,
            refused: None,
            status: Status::Off,
            queue: None,
            generation: 0,
            arrived: Vec::new(),
            playing: None,
            run: run_live,
        }
    }
}

/// The streamer's ArrowCloud key, or the status that explains why there is
/// none.
fn wanted_api_key() -> Result<String, Status> {
    let config = deadsync_config::runtime::get();
    // An ArrowCloud feature: off whenever ArrowCloud itself is off.
    if !config.enable_arrowcloud || !config.requestline.enabled {
        return Err(Status::Off);
    }
    let side = match config.requestline.side {
        RequestlineSide::P1 => PlayerSide::P1,
        RequestlineSide::P2 => PlayerSide::P2,
    };
    if !profile::is_session_side_joined(side) || profile::is_session_side_guest(side) {
        return Err(Status::NoKey);
    }
    let key = profile::get_for_side(side).arrowcloud_api_key;
    let key = key.trim();
    if key.is_empty() {
        return Err(Status::NoKey);
    }
    Ok(key.to_owned())
}

/// The gameplay side whose chart a song start reports.
pub(crate) fn requests_side() -> GameplayInputPlayerSide {
    match deadsync_config::runtime::get().requestline.side {
        RequestlineSide::P1 => GameplayInputPlayerSide::P1,
        RequestlineSide::P2 => GameplayInputPlayerSide::P2,
    }
}

impl Runtime {
    /// Every frame: apply what the worker published and start a wanted
    /// worker once the one it replaces has exited. Never blocks.
    pub(crate) fn poll(&mut self) {
        if let Some(worker) = &self.worker {
            // Checked first: a finished worker has published everything.
            let finished = worker.thread.is_finished();
            let cancelled = worker.cancel.load(Ordering::Acquire);
            if !cancelled {
                let updates: Vec<Update> = worker.updates.try_iter().collect();
                for update in updates {
                    self.apply(update);
                }
            }
            if finished {
                let worker = self.worker.take().unwrap();
                let _ = worker.thread.join();
                if !cancelled && let Some(session) = self.session.take() {
                    if self.status.is_final() {
                        self.refused = Some((session.api_key, self.status.clone()));
                    } else {
                        deadlib_log::warn!("Requestline stopped unexpectedly.");
                        self.set_status(Status::Unreachable);
                    }
                }
            }
        }
        // Wait for a cancelled worker to exit before replacing it, so quick
        // settings changes can never accumulate threads.
        if self.worker.is_none()
            && let Some(session) = &mut self.session
            && let Some(inbox) = session.inbox.take()
        {
            self.worker = spawn(self.run, session.api_key.clone(), inbox);
            if self.worker.is_none() {
                self.session = None;
                self.set_status(Status::Unreachable);
            }
        }
    }

    /// Connects with the current settings and profile, or stops. Called on
    /// entering song select and starting a song, never every frame.
    pub(crate) fn refresh(&mut self) {
        self.want(wanted_api_key());
    }

    /// Requestline or ArrowCloud settings changed: try a refused key again.
    pub(crate) fn settings_changed(&mut self) {
        self.refused = None;
        self.refresh();
    }

    /// Entering song select: connect if needed and make sure the server has
    /// this machine's library.
    pub(crate) fn sync_library(&mut self) {
        self.refresh();
        self.send(Command::SyncLibrary);
    }

    /// A song started (not a restart). A song still playing, such as the
    /// previous course stage, ends first so every start has its end.
    pub(crate) fn song_started(&mut self, song: &SongData, chart_hash: &str) {
        let Some(song_id) = song_path(song) else {
            return;
        };
        self.refresh();
        self.song_ended(false);
        self.send(Command::Started {
            song_id: song_id.clone(),
            chart_hash: chart_hash.trim().to_ascii_lowercase(),
            at: Instant::now(),
        });
        self.playing = Some(song_id);
    }

    /// Gameplay ended without a restart. A passed or failed song shows on
    /// the page as last played; a `quit` one puts its request back in line.
    pub(crate) fn song_ended(&mut self, quit: bool) {
        if let Some(song_id) = self.playing.take() {
            self.send(Command::Ended {
                song_id,
                quit,
                at: Instant::now(),
            });
        }
    }

    /// The in-game requests switch. Does nothing unless linked; the new state
    /// arrives in the server's reply.
    pub(crate) fn set_requests_open(&self, open: bool) {
        if matches!(self.status, Status::Linked { .. }) {
            self.send(Command::SetOpen(open));
        }
    }

    /// Takes a request off the queue without playing it. Does nothing unless
    /// linked.
    pub(crate) fn remove_request(&self, id: String) {
        if matches!(self.status, Status::Linked { .. }) {
            self.send(Command::Remove(id));
        }
    }

    pub(crate) fn status(&self) -> &Status {
        &self.status
    }

    /// Cheap change check: compare with the last value seen before taking a
    /// snapshot.
    pub(crate) fn queue_generation(&self) -> u64 {
        self.generation
    }

    /// The queue while linked; `None` when off or not connected.
    pub(crate) fn queue_snapshot(&self) -> Option<Arc<QueueSnapshot>> {
        self.queue.clone()
    }

    /// Requests that arrived since the last call, oldest first. Never the
    /// queue already there when the game (re)connected.
    pub(crate) fn take_new_requests(&mut self) -> Vec<QueueEntry> {
        std::mem::take(&mut self.arrived)
    }

    /// App exit: tells the worker to close its socket without waiting for it.
    pub(crate) fn shutdown(&mut self) {
        self.stop();
    }

    fn want(&mut self, wanted: Result<String, Status>) {
        let api_key = match wanted {
            Ok(api_key) => api_key,
            Err(status) => {
                self.stop();
                self.set_status(status);
                return;
            }
        };
        if let Some((refused, status)) = &self.refused
            && (*refused == api_key || *status == Status::Upgrade)
        {
            let status = status.clone();
            self.stop();
            self.set_status(status);
            return;
        }
        if self
            .session
            .as_ref()
            .is_some_and(|session| session.api_key == api_key)
        {
            return;
        }
        self.stop();
        let (commands, inbox) = mpsc::channel();
        self.session = Some(Session {
            api_key,
            commands,
            inbox: Some(inbox),
        });
        self.set_status(Status::Checking);
        self.poll();
    }

    /// Cancels the worker without waiting; dropping the session's sender
    /// also wakes a worker waiting to reconnect.
    fn stop(&mut self) {
        self.session = None;
        if let Some(worker) = &self.worker {
            worker.cancel.store(true, Ordering::Release);
        }
    }

    fn send(&self, command: Command) {
        if let Some(session) = &self.session {
            let _ = session.commands.send(command);
        }
    }

    fn apply(&mut self, update: Update) {
        match update {
            Update::Status(status) => self.set_status(status),
            Update::Queue(entries) => {
                self.generation = self.generation.wrapping_add(1);
                self.queue = Some(Arc::new(QueueSnapshot {
                    generation: self.generation,
                    entries,
                }));
            }
            Update::Arrived(entries) => {
                self.arrived.extend(entries);
                let over = self.arrived.len().saturating_sub(MAX_ARRIVED);
                self.arrived.drain(..over);
            }
        }
    }

    fn set_status(&mut self, status: Status) {
        // A queue is only true while linked; anything else forgets it.
        if !matches!(status, Status::Linked { .. }) && self.queue.take().is_some() {
            self.generation = self.generation.wrapping_add(1);
        }
        self.status = status;
    }
}

fn spawn(run: Runner, api_key: String, inbox: Receiver<Command>) -> Option<Worker> {
    let cancel = Arc::new(AtomicBool::new(false));
    let worker_cancel = Arc::clone(&cancel);
    let (publish, updates) = mpsc::channel();
    // Updates are events, not replaceable state: arrivals must not be lost
    // between frames, so they travel on a channel.
    match std::thread::Builder::new()
        .name("requestline".into())
        .spawn(move || {
            run(&api_key, &inbox, &worker_cancel, &mut |update| {
                let _ = publish.send(update);
            });
        }) {
        Ok(thread) => Some(Worker {
            cancel,
            updates,
            thread,
        }),
        Err(error) => {
            deadlib_log::warn!("Could not start Requestline: {error}");
            None
        }
    }
}

impl Drop for Runtime {
    fn drop(&mut self) {
        self.stop();
        // Never wait for the network on the window thread.
        if let Some(worker) = self.worker.take()
            && worker.thread.is_finished()
        {
            let _ = worker.thread.join();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc::RecvTimeoutError;
    use std::time::Duration;

    /// A worker that reports what it was given and publishes on request.
    fn fake(
        api_key: &str,
        commands: &Receiver<Command>,
        cancel: &AtomicBool,
        publish: &mut dyn FnMut(Update),
    ) {
        publish(Update::Status(Status::Checking));
        if api_key == "refused" {
            publish(Update::Status(Status::BadKey));
            return;
        }
        publish(Update::Status(Status::Linked {
            page: api_key.to_owned(),
            requests_open: true,
        }));
        while !cancel.load(Ordering::Acquire) {
            match commands.recv_timeout(Duration::from_millis(5)) {
                Ok(Command::Remove(id)) => publish(Update::Arrived(vec![QueueEntry {
                    id,
                    song_id: "p/s".into(),
                    title: String::new(),
                    name: String::new(),
                    chart: None,
                }])),
                Ok(Command::SetOpen(open)) => publish(Update::Queue(
                    (0..usize::from(open))
                        .map(|_| QueueEntry {
                            id: "q".into(),
                            song_id: "p/s".into(),
                            title: String::new(),
                            name: String::new(),
                            chart: None,
                        })
                        .collect(),
                )),
                Ok(_) | Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => return,
            }
        }
    }

    fn runtime() -> Runtime {
        let mut runtime = Runtime::default();
        runtime.run = fake;
        runtime
    }

    fn poll_until(runtime: &mut Runtime, done: impl Fn(&Runtime) -> bool) {
        let until = Instant::now() + Duration::from_secs(3);
        while !done(runtime) {
            assert!(Instant::now() < until, "status stayed {:?}", runtime.status);
            runtime.poll();
            std::thread::yield_now();
        }
    }

    fn linked(page: &str) -> Status {
        Status::Linked {
            page: page.into(),
            requests_open: true,
        }
    }

    #[test]
    fn requestline_runtime_replaces_workers_one_at_a_time() {
        let mut runtime = runtime();
        runtime.want(Ok("first".into()));
        poll_until(&mut runtime, |r| r.status == linked("first"));
        runtime.set_requests_open(true);
        poll_until(&mut runtime, |r| r.queue.is_some());
        let generation = runtime.queue_generation();

        // The same key again keeps the worker.
        let first = Arc::clone(&runtime.worker.as_ref().unwrap().cancel);
        runtime.want(Ok("first".into()));
        assert!(!first.load(Ordering::Acquire));

        // A new key cancels the old worker and forgets its queue at once.
        runtime.want(Ok("second".into()));
        assert!(first.load(Ordering::Acquire));
        assert_eq!(runtime.status, Status::Checking);
        assert!(runtime.queue_snapshot().is_none());
        assert!(runtime.queue_generation() > generation);
        poll_until(&mut runtime, |r| r.status == linked("second"));
        assert!(
            !runtime
                .worker
                .as_ref()
                .unwrap()
                .cancel
                .load(Ordering::Acquire)
        );

        runtime.want(Err(Status::NoKey));
        assert_eq!(runtime.status, Status::NoKey);
        poll_until(&mut runtime, |r| r.worker.is_none());
        assert_eq!(
            runtime.status,
            Status::NoKey,
            "a stopped worker publishes nothing"
        );
    }

    #[test]
    fn requestline_runtime_remembers_refusals_until_settings_change() {
        let mut runtime = runtime();
        runtime.want(Ok("refused".into()));
        poll_until(&mut runtime, |r| r.worker.is_none() && r.session.is_none());
        assert_eq!(runtime.status, Status::BadKey);
        runtime.want(Ok("refused".into()));
        assert!(runtime.session.is_none(), "not asked again");
        assert_eq!(runtime.status, Status::BadKey);
        runtime.want(Ok("other".into()));
        poll_until(&mut runtime, |r| r.status == linked("other"));
        runtime.refused = None;
        runtime.want(Ok("refused".into()));
        poll_until(&mut runtime, |r| r.status == Status::BadKey);
    }

    #[test]
    fn requestline_runtime_keeps_arrivals_and_queues_commands_for_the_next_worker() {
        let mut runtime = runtime();
        runtime.want(Ok("page".into()));
        // Sent before the worker even linked: delivered, not lost.
        runtime.send(Command::Remove("r1".into()));
        runtime.send(Command::Remove("r2".into()));
        poll_until(&mut runtime, |r| r.arrived.len() == 2);
        let ids: Vec<String> = runtime
            .take_new_requests()
            .into_iter()
            .map(|e| e.id)
            .collect();
        assert_eq!(ids, ["r1", "r2"]);
        assert!(runtime.take_new_requests().is_empty());
        runtime.shutdown();
        assert!(
            runtime
                .worker
                .as_ref()
                .unwrap()
                .cancel
                .load(Ordering::Acquire)
        );
    }
}
