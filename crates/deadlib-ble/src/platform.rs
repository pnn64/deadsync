use crate::{Device, Event, EventHandler, Selection, Shared, Subscription};
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

#[cfg_attr(windows, path = "platform/windows.rs")]
#[cfg_attr(target_os = "macos", path = "platform/macos.rs")]
#[cfg_attr(target_os = "linux", path = "platform/linux.rs")]
mod native;

pub const SUPPORTED: bool = true;
const SCAN_POLL_INTERVAL: Duration = Duration::from_millis(250);
const RETRY_INTERVAL: Duration = Duration::from_secs(2);
const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);

pub(crate) fn start_worker<const N: usize>(
    subscription: Subscription,
    desired: Arc<Mutex<Selection<N>>>,
    shared: Arc<Shared>,
    on_event: EventHandler<N>,
) {
    thread::Builder::new()
        .name("ble-monitor".to_owned())
        .spawn(move || {
            let mut env = native::Environment::default();
            while !shared.stopped.load(Ordering::Acquire) {
                if !desired
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner)
                    .enabled
                {
                    set_disabled(&shared);
                    on_event(&Selection::default(), Event::Disabled);
                    thread::sleep(SCAN_POLL_INTERVAL);
                } else if let Err(error) =
                    run_enabled(&mut env, subscription, &desired, &shared, on_event)
                {
                    set_error(&shared, error);
                    on_event(&Selection::default(), Event::Unavailable);
                    thread::sleep(RETRY_INTERVAL);
                }
            }
        })
        .expect("BLE worker thread must start");
}

fn run_enabled<const N: usize>(
    env: &mut native::Environment,
    subscription: Subscription,
    desired: &Mutex<Selection<N>>,
    shared: &Shared,
    on_event: EventHandler<N>,
) -> Result<(), String> {
    let mut worker = Worker::default();
    let mut radio = native::Radio::open(env, subscription, worker.inbox.clone())?;
    loop {
        let current = desired
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone();
        if !current.enabled || shared.stopped.load(Ordering::Acquire) {
            let _ = radio.scan(false);
            for device in &worker.devices {
                if let Some(link) = &device.link {
                    radio.disconnect(link.token);
                }
            }
            set_disabled(shared);
            on_event(&current, Event::Disabled);
            return Ok(());
        }
        worker.step(&mut radio, &current, shared, on_event)?;
        radio.wait()?;
    }
}

// Backends own OS objects. Only the monitor thread publishes snapshots and
// calls into the application. Tokens distinguish late callbacks after reselect.
trait Backend {
    fn wait(&mut self) -> Result<(), String> {
        thread::sleep(SCAN_POLL_INTERVAL);
        Ok(())
    }
    fn scan(&mut self, enabled: bool) -> Result<(), String>;
    fn connect(&mut self, id: &str, token: u64);
    fn disconnect(&mut self, token: u64);
    fn poll(&mut self) -> Result<(), String> {
        Ok(())
    }
    fn discover(&mut self, _worker: &mut Worker) -> Result<(), String> {
        Ok(())
    }
}

enum Packet {
    Inline(u8, [u8; 64]),
    Long(Box<[u8]>),
}
impl Packet {
    fn copy(value: &[u8]) -> Self {
        if value.len() > 64 {
            return Self::Long(value.into());
        }
        let mut buf = [0; 64];
        buf[..value.len()].copy_from_slice(value);
        Self::Inline(value.len() as u8, buf)
    }
    fn bytes(&self) -> &[u8] {
        match self {
            Self::Inline(n, b) => &b[..*n as usize],
            Self::Long(b) => b,
        }
    }
}
enum Signal {
    #[cfg(any(windows, target_os = "macos"))]
    Found(String, String),
    Ready(u64, Option<String>),
    Value(u64, Packet),
    Lost(u64),
}
#[derive(Clone, Default)]
struct Inbox(Arc<Mutex<Vec<Signal>>>);
impl Inbox {
    fn send(&self, event: Signal) {
        self.0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .push(event);
    }
    fn value(&self, token: u64, value: &[u8]) {
        self.send(Signal::Value(token, Packet::copy(value)));
    }
}

struct Link {
    token: u64,
    starting: bool,
    early: Vec<Packet>,
}
struct Entry {
    device: Device,
    link: Option<Link>,
    last_attempt: Option<Instant>,
}

#[derive(Default)]
struct Worker {
    inbox: Inbox,
    batch: Vec<Signal>,
    devices: Vec<Entry>,
    scanning: bool,
    published: bool,
    next_token: u64,
}

fn name<'a>(local: Option<&'a str>, advertised: Option<&'a str>) -> Option<&'a str> {
    [local, advertised]
        .into_iter()
        .flatten()
        .map(str::trim)
        .find(|s| !s.is_empty())
}

impl Worker {
    fn found(&mut self, id: &str, label: &str) {
        if let Some(entry) = self.devices.iter_mut().find(|e| e.device.id == id) {
            if entry.device.label != label {
                label.clone_into(&mut entry.device.label);
                self.published = false;
            }
        } else {
            // Allocate on first sighting only. Leave room for a group of
            // nearby monitors without repeatedly moving the connection state.
            if self.devices.is_empty() {
                self.devices.reserve_exact(16);
            }
            self.devices.push(Entry {
                device: Device {
                    id: id.into(),
                    label: label.into(),
                },
                link: None,
                last_attempt: None,
            });
            self.published = false;
        }
    }

    fn publish(&mut self, shared: &Shared) {
        if self.published {
            return;
        }
        self.published = true;
        let mut discovery = shared
            .discovery
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if discovery.devices.len() == self.devices.len()
            && discovery
                .devices
                .iter()
                .all(|d| self.devices.iter().any(|e| e.device == *d))
        {
            return;
        }
        discovery.devices.clear();
        discovery
            .devices
            .extend(self.devices.iter().map(|e| e.device.clone()));
        discovery
            .devices
            .sort_unstable_by(|a, b| a.label.cmp(&b.label).then_with(|| a.id.cmp(&b.id)));
        shared.generation.fetch_add(1, Ordering::Release);
    }

    fn step<const N: usize>(
        &mut self,
        radio: &mut impl Backend,
        current: &Selection<N>,
        shared: &Shared,
        on_event: EventHandler<N>,
    ) -> Result<(), String> {
        for entry in &mut self.devices {
            if entry.last_attempt.is_some()
                && !current
                    .device_ids
                    .iter()
                    .flatten()
                    .any(|id| id.as_ref() == entry.device.id)
            {
                if let Some(link) = entry.link.take() {
                    radio.disconnect(link.token);
                }
                entry.last_attempt = None;
            }
        }
        radio.poll()?;
        {
            let mut queue = self
                .inbox
                .0
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            std::mem::swap(&mut self.batch, &mut *queue);
        }
        let mut batch = std::mem::take(&mut self.batch);
        for event in batch.drain(..) {
            let token = match &event {
                #[cfg(any(windows, target_os = "macos"))]
                Signal::Found(id, label) => {
                    self.found(id, label);
                    continue;
                }
                Signal::Ready(t, _) | Signal::Value(t, _) | Signal::Lost(t) => *t,
            };
            let Some(entry) = self
                .devices
                .iter_mut()
                .find(|e| e.link.as_ref().is_some_and(|l| l.token == token))
            else {
                continue;
            };
            let id = entry.device.id.as_str();
            let link = entry.link.as_mut().unwrap();
            let notify = |value: &Packet| {
                on_event(
                    current,
                    Event::Notification {
                        device_id: id,
                        value: value.bytes(),
                    },
                )
            };
            match event {
                Signal::Ready(_, label) => {
                    if !link.starting {
                        continue;
                    }
                    link.starting = false;
                    on_event(current, Event::Connected(id));
                    if let Some(label) = label
                        && label != entry.device.label
                    {
                        entry.device.label = label;
                        self.published = false;
                    }
                    for value in link.early.drain(..) {
                        notify(&value);
                    }
                }
                Signal::Value(_, value) => {
                    if link.starting {
                        link.early.push(value)
                    } else {
                        notify(&value)
                    }
                }
                Signal::Lost(_) => {
                    radio.disconnect(token);
                    entry.link = None;
                    on_event(current, Event::Disconnected(id));
                }
                #[cfg(any(windows, target_os = "macos"))]
                Signal::Found(..) => unreachable!(),
            }
        }
        self.batch = batch;
        let active = self.devices.iter().any(|e| e.link.is_some());
        let connecting = active
            && self
                .devices
                .iter()
                .any(|e| e.link.as_ref().is_some_and(|l| l.starting));
        let missing = current
            .device_ids
            .iter()
            .flatten()
            .any(|id| !self.devices.iter().any(|e| e.device.id == id.as_ref()));
        let scan = scan_needed(connecting, current.discover, active, missing);
        if self.scanning != scan {
            if scan {
                radio.scan(true)?;
            } else {
                let _ = radio.scan(false);
            }
            self.scanning = scan;
            set_scanning(shared, scan);
        }
        if scan {
            radio.discover(self)?;
        }
        if scan || !self.devices.is_empty() {
            self.publish(shared);
        }
        if connecting {
            return Ok(());
        }
        let ready = current.device_ids.iter().flatten().find_map(|id| {
            self.devices.iter().position(|e| {
                e.device.id == id.as_ref()
                    && e.link.is_none()
                    && e.last_attempt.is_none_or(|t| t.elapsed() >= RETRY_INTERVAL)
            })
        });
        if let Some(index) = ready {
            let entry = &mut self.devices[index];
            if self.scanning {
                let _ = radio.scan(false);
                self.scanning = false;
                set_scanning(shared, false);
            }
            self.next_token += 1;
            on_event(current, Event::Connecting(&entry.device.id));
            entry.last_attempt = Some(Instant::now());
            entry.link = Some(Link {
                token: self.next_token,
                starting: true,
                early: Vec::new(),
            });
            radio.connect(&entry.device.id, self.next_token);
        }
        Ok(())
    }
}

const fn scan_needed(
    connecting: bool,
    discover: bool,
    has_monitor: bool,
    missing_device: bool,
) -> bool {
    !connecting && (missing_device || (discover && !has_monitor))
}

fn set_disabled(shared: &Shared) {
    let mut discovery = shared
        .discovery
        .write()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    if discovery.scanning || discovery.error.is_some() {
        discovery.scanning = false;
        discovery.error = None;
        shared.generation.fetch_add(1, Ordering::Release);
    }
}

fn set_scanning(shared: &Shared, scanning: bool) {
    let mut discovery = shared
        .discovery
        .write()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    if discovery.scanning != scanning || discovery.error.is_some() {
        discovery.scanning = scanning;
        discovery.error = None;
        shared.generation.fetch_add(1, Ordering::Release);
    }
}

fn set_error(shared: &Shared, error: String) {
    let mut discovery = shared
        .discovery
        .write()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    if discovery.scanning || discovery.error.as_deref() != Some(error.as_str()) {
        discovery.scanning = false;
        discovery.error = Some(error);
        shared.generation.fetch_add(1, Ordering::Release);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn discovery_generation_advances_only_when_visible_status_changes() {
        let shared = Shared::default();
        let generation = shared.generation.load(Ordering::Acquire);

        set_scanning(&shared, false);
        assert_eq!(shared.generation.load(Ordering::Acquire), generation);

        set_scanning(&shared, true);
        let scanning_generation = shared.generation.load(Ordering::Acquire);
        assert!(scanning_generation > generation);

        set_scanning(&shared, true);
        assert_eq!(
            shared.generation.load(Ordering::Acquire),
            scanning_generation
        );
    }

    #[test]
    fn scan_stops_during_connection_and_live_preview() {
        assert!(scan_needed(false, true, false, false));
        assert!(!scan_needed(true, true, false, false));
        assert!(!scan_needed(false, true, true, false));
        assert!(scan_needed(false, false, true, true));
    }
    #[derive(Default)]
    struct Mock {
        scanning: bool,
        connections: Vec<(String, u64)>,
        stopped: Vec<u64>,
    }
    impl Backend for Mock {
        fn scan(&mut self, enabled: bool) -> Result<(), String> {
            self.scanning = enabled;
            Ok(())
        }
        fn connect(&mut self, id: &str, token: u64) {
            assert!(!self.scanning);
            self.connections.push((id.into(), token));
        }
        fn disconnect(&mut self, token: u64) {
            self.stopped.push(token);
        }
    }
    fn desired(a: &str, b: &str) -> Selection<2> {
        Selection {
            enabled: true,
            discover: true,
            device_ids: [Some(a.into()), Some(b.into())],
        }
    }

    #[test]
    fn names_uuids_and_snapshot_order() {
        assert_eq!(name(Some("  "), Some("  COROS PACE  ")), Some("COROS PACE"));
        assert_eq!(
            name(Some("Polar H10"), Some("Polar Advertisement")),
            Some("Polar H10")
        );
        assert_eq!(name(None, Some("")), None);
        let id = crate::Uuid::from_u128(0x00112233_4455_6677_8899_aabbccddeeff);
        assert_eq!(id.to_string(), "00112233-4455-6677-8899-aabbccddeeff");
        let mut worker = Worker::default();
        let shared = Shared::default();
        worker.found("b", "Beta");
        worker.found("a", "Beta");
        worker.found("z", "Alpha");
        worker.publish(&shared);
        let ids = || {
            shared
                .discovery
                .read()
                .unwrap()
                .devices
                .iter()
                .map(|d| d.id.clone())
                .collect::<Vec<_>>()
        };
        assert_eq!(ids(), ["z", "a", "b"]);
        let generation = || shared.generation.load(Ordering::Acquire);
        let first = generation();
        worker.found("b", "Beta");
        worker.publish(&shared);
        assert_eq!(generation(), first);
        worker.found("z", "Z");
        worker.publish(&shared);
        assert_eq!(generation(), first + 1);
        assert_eq!(ids(), ["a", "b", "z"]);
        set_error(&shared, "offline".into());
        set_error(&shared, "offline".into());
        assert_eq!(generation(), first + 2);
        set_disabled(&shared);
        assert_eq!(generation(), first + 3);
        assert_eq!(ids(), ["a", "b", "z"]);
    }

    #[test]
    fn selected_priority_serializes_and_duplicates_share_a_link() {
        let mut w = Worker::default();
        let mut radio = Mock::default();
        let shared = Shared::default();
        let want = desired("b", "a");
        w.found("a", "A");
        w.step(&mut radio, &want, &shared, |_, e| {
            assert!(matches!(e, Event::Connecting("a")))
        })
        .unwrap();
        w.found("b", "B");
        w.step(&mut radio, &want, &shared, |_, _| panic!()).unwrap();
        assert_eq!(radio.connections, [("a".into(), 1)]);
        w.inbox.send(Signal::Ready(1, Some("New label".into())));
        w.step(&mut radio, &want, &shared, |_, _| {}).unwrap();
        assert_eq!(radio.connections, [("a".into(), 1), ("b".into(), 2)]);
        assert_eq!(
            shared.discovery.read().unwrap().devices[1].label,
            "New label"
        );
        w.inbox.send(Signal::Ready(2, None));
        w.step(&mut radio, &desired("b", "b"), &shared, |_, e| {
            assert!(matches!(e, Event::Connected("b")))
        })
        .unwrap();
        assert_eq!(radio.stopped, [1]);
        assert_eq!(radio.connections.len(), 2);
        assert!(!radio.scanning);
        w.inbox.value(1, &[9]);
        w.step(
            &mut radio,
            &desired("b", "missing"),
            &shared,
            |_, _| panic!(),
        )
        .unwrap();
        assert!(radio.scanning);
    }

    #[test]
    fn retry_uses_selection_order_and_rejects_late_callbacks() {
        let mut w = Worker::default();
        w.found("a", "Alpha");
        w.found("b", "Beta");
        let mut radio = Mock::default();
        let shared = Shared::default();
        let want = desired("b", "a");
        w.step(&mut radio, &want, &shared, |_, _| {}).unwrap();
        assert_eq!(radio.connections, [("b".into(), 1)]);
        w.inbox.send(Signal::Lost(1));
        w.step(&mut radio, &desired("b", "b"), &shared, |_, e| {
            assert!(matches!(e, Event::Disconnected("b")))
        })
        .unwrap();
        assert_eq!(radio.connections.len(), 1);
        w.devices[1].last_attempt = Some(Instant::now() - RETRY_INTERVAL);
        w.step(&mut radio, &want, &shared, |_, _| {}).unwrap();
        assert_eq!(radio.connections[1], ("b".into(), 2));
        w.inbox.send(Signal::Ready(1, None));
        w.inbox.send(Signal::Lost(1));
        w.step(&mut radio, &want, &shared, |_, _| panic!()).unwrap();
        assert_eq!(radio.stopped, [1]);
        assert_eq!(radio.connections.len(), 2);
    }

    #[test]
    fn early_and_long_values_are_delivered_once_in_order() {
        static LOG: Mutex<Vec<usize>> = Mutex::new(Vec::new());
        let mut w = Worker::default();
        let mut radio = Mock::default();
        let shared = Shared::default();
        let want = desired("b", "b");
        w.found("b", "Beta");
        w.step(&mut radio, &want, &shared, |_, _| {}).unwrap();
        w.inbox.value(1, &[1; 3]);
        w.step(&mut radio, &want, &shared, |_, _| panic!()).unwrap();
        w.inbox.send(Signal::Ready(1, None));
        for n in [0, 20, 64, 65, 512] {
            w.inbox.value(1, &[1; 512][..n]);
        }
        w.step(&mut radio, &want, &shared, |_, e| {
            LOG.lock().unwrap().push(match e {
                Event::Connected("b") => usize::MAX,
                Event::Notification {
                    device_id: "b",
                    value,
                } => {
                    assert!(value.iter().all(|&b| b == 1));
                    value.len()
                }
                _ => panic!(),
            })
        })
        .unwrap();
        assert_eq!(*LOG.lock().unwrap(), [usize::MAX, 3, 0, 20, 64, 65, 512]);
    }
}
