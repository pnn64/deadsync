//! BlueZ ObjectManager and GATT via the system D-Bus. All adapters share a
//! single private bus connection and one managed-object reply per scan pass.
#[path = "linux/dbus.rs"]
mod dbus;
use super::*;
use dbus::{Bus, Iter, Message};
use std::ffi::{CStr, CString};

const ADAPTER: &CStr = c"org.bluez.Adapter1";
const DEVICE: &CStr = c"org.bluez.Device1";
const CHARACTERISTIC: &CStr = c"org.bluez.GattCharacteristic1";

fn objects(bus: &Bus) -> Result<Message, String> {
    bus.call(Message::method(
        c"/",
        c"org.freedesktop.DBus.ObjectManager",
        c"GetManagedObjects",
    )?)
}
fn label(props: Iter<'_>) -> Option<&str> {
    name(
        props.get(c"Alias").and_then(Iter::string),
        props.get(c"Name").and_then(Iter::string),
    )
}
fn contains(items: Option<Iter<'_>>, key: &CStr) -> bool {
    items.is_some_and(|v| {
        v.items().any(|s| {
            s.text()
                .is_some_and(|t| t.to_bytes().eq_ignore_ascii_case(key.to_bytes()))
        })
    })
}

#[derive(Default)]
pub(super) struct Environment {}

pub(super) struct Radio {
    bus: Bus,
    adapters: Vec<CString>,
    service: CString,
    characteristic: CString,
    fallback: &'static str,
    inbox: Inbox,
    connections: Vec<Connection>,
    scanning: bool,
}
enum Phase {
    Connecting(u32),
    Resolving,
    Subscribing(u32),
    Live,
    Lost,
}
struct Connection {
    token: u64,
    path: CString,
    characteristic: Option<CString>,
    phase: Phase,
    started: Instant,
    name: Option<String>,
}
impl Connection {
    fn lost(&mut self, inbox: &Inbox) {
        if !matches!(self.phase, Phase::Lost) {
            self.phase = Phase::Lost;
            inbox.send(Signal::Lost(self.token));
        }
    }
    fn receive(&mut self, msg: &Message, inbox: &Inbox) {
        let (serial, ok) = msg.reply();
        match self.phase {
            Phase::Connecting(n) if serial == n => {
                if ok {
                    self.phase = Phase::Resolving;
                } else {
                    self.lost(inbox);
                }
            }
            Phase::Subscribing(n) if serial == n => {
                if ok {
                    self.phase = Phase::Live;
                    inbox.send(Signal::Ready(self.token, self.name.take()));
                } else {
                    self.lost(inbox);
                }
            }
            _ => {}
        }
        let Some(path) = msg.changed_path() else {
            return;
        };
        let args = msg.args();
        if path == self.path.as_c_str() && args.text() == Some(DEVICE) {
            if args.next().get(c"Connected").and_then(Iter::boolean) == Some(false) {
                self.lost(inbox);
            }
        } else if self.characteristic.as_deref() == Some(path)
            && args.text() == Some(CHARACTERISTIC)
            && let Some(data) = args.next().get(c"Value").and_then(Iter::bytes)
        {
            inbox.value(self.token, data);
        }
    }
    fn resolve(&mut self, bus: &Bus, uuid: &CStr) -> Result<(), String> {
        let snapshot = objects(bus)?;
        let entries = snapshot.args();
        let Some(props) = entries.get(&self.path).and_then(|v| v.get(DEVICE)) else {
            return Err("Device disappeared".into());
        };
        if props.get(c"ServicesResolved").and_then(Iter::boolean) != Some(true) {
            return Ok(());
        }
        self.name = label(props).map(str::to_owned);
        for (path, interfaces) in entries.dict() {
            if !path
                .to_bytes()
                .strip_prefix(self.path.as_bytes())
                .is_some_and(|s| s.starts_with(b"/"))
            {
                continue;
            }
            if let Some(ch) = interfaces.get(CHARACTERISTIC)
                && ch
                    .get(c"UUID")
                    .and_then(Iter::text)
                    .is_some_and(|id| id.to_bytes().eq_ignore_ascii_case(uuid.to_bytes()))
                && contains(ch.get(c"Flags"), c"notify")
            {
                self.characteristic = Some(path.into());
                self.started = Instant::now();
                self.phase = Phase::Subscribing(bus.send(Message::method(
                    path,
                    CHARACTERISTIC,
                    c"StartNotify",
                )?)?);
                return Ok(());
            }
        }
        Err("BLE characteristic notifications are unavailable".into())
    }
}
impl Radio {
    pub(super) fn open(
        _: &mut Environment,
        sub: Subscription,
        inbox: Inbox,
    ) -> Result<Self, String> {
        let bus = Bus::open()?;
        let adapters: Vec<CString> = objects(&bus)?
            .args()
            .dict()
            .filter_map(|(path, i)| i.get(ADAPTER).map(|_| path.into()))
            .collect();
        if adapters.is_empty() {
            return Err("No Bluetooth adapter found".into());
        }
        Ok(Self {
            bus,
            adapters,
            service: CString::new(sub.service.to_string()).unwrap(),
            characteristic: CString::new(sub.characteristic.to_string()).unwrap(),
            fallback: sub.unnamed_device_label,
            inbox,
            connections: Vec::new(),
            scanning: false,
        })
    }
    fn receive(&mut self, ms: i32) -> Result<(), String> {
        self.bus.read(ms)?;
        while let Some(msg) = self.bus.pop() {
            for c in &mut self.connections {
                c.receive(&msg, &self.inbox);
            }
        }
        for c in &mut self.connections {
            if matches!(c.phase, Phase::Live | Phase::Lost) {
                continue;
            }
            if c.started.elapsed() >= CONNECT_TIMEOUT
                || (matches!(c.phase, Phase::Resolving)
                    && c.resolve(&self.bus, &self.characteristic).is_err())
            {
                c.lost(&self.inbox);
            }
        }
        Ok(())
    }
}
impl Backend for Radio {
    fn scan(&mut self, enabled: bool) -> Result<(), String> {
        if self.scanning == enabled {
            return Ok(());
        }
        for adapter in &self.adapters {
            if enabled {
                self.bus.call(Message::power_on(adapter)?)?;
                self.bus.call(
                    Message::method(adapter, ADAPTER, c"SetDiscoveryFilter")?
                        .filter(&self.service)?,
                )?;
                self.bus
                    .call(Message::method(adapter, ADAPTER, c"StartDiscovery")?)?;
            } else {
                let _ = self
                    .bus
                    .call(Message::method(adapter, ADAPTER, c"StopDiscovery")?);
            }
        }
        self.scanning = enabled;
        Ok(())
    }
    fn poll(&mut self) -> Result<(), String> {
        self.receive(0)
    }
    fn discover(&mut self, worker: &mut Worker) -> Result<(), String> {
        if self.scanning {
            let snapshot = objects(&self.bus)?;
            for (path, interfaces) in snapshot.args().dict() {
                if let Some(props) = interfaces.get(DEVICE)
                    && contains(props.get(c"UUIDs"), &self.service)
                    && let Some(id) = path
                        .to_str()
                        .ok()
                        .and_then(|s| s.strip_prefix("/org/bluez/"))
                {
                    worker.found(id, label(props).unwrap_or(self.fallback));
                }
            }
        }
        Ok(())
    }
    fn wait(&mut self) -> Result<(), String> {
        // Wake promptly for connection and subscription replies without
        // changing the cadence at which events reach the application.
        let until = Instant::now() + SCAN_POLL_INTERVAL;
        while let Some(time) = until.checked_duration_since(Instant::now()) {
            if !self
                .connections
                .iter()
                .any(|c| matches!(c.phase, Phase::Connecting(_) | Phase::Subscribing(_)))
            {
                thread::sleep(time);
                break;
            }
            self.receive(time.as_millis() as i32 + 1)?;
        }
        Ok(())
    }
    fn connect(&mut self, id: &str, token: u64) {
        // IDs come from GetManagedObjects, never directly from profile text.
        let path = CString::new(format!("/org/bluez/{id}")).unwrap();
        let begin = || -> Result<Phase, String> {
            let snapshot = objects(&self.bus)?;
            let connected = snapshot
                .args()
                .get(&path)
                .and_then(|i| i.get(DEVICE))
                .and_then(|d| d.get(c"Connected"))
                .and_then(Iter::boolean)
                == Some(true);
            if connected {
                Ok(Phase::Resolving)
            } else {
                Ok(Phase::Connecting(
                    self.bus.send(Message::method(&path, DEVICE, c"Connect")?)?,
                ))
            }
        };
        match begin() {
            Ok(phase) => {
                self.connections.push(Connection {
                    token,
                    path,
                    characteristic: None,
                    phase,
                    started: Instant::now(),
                    name: None,
                });
                let _ = self.receive(0);
            }
            Err(_) => self.inbox.send(Signal::Lost(token)),
        }
    }
    fn disconnect(&mut self, token: u64) {
        if let Some(index) = self.connections.iter().position(|c| c.token == token) {
            let conn = self.connections.swap_remove(index);
            if let Some(path) = conn.characteristic
                && let Ok(msg) = Message::method(&path, CHARACTERISTIC, c"StopNotify")
            {
                let _ = self.bus.send(msg);
            }
            if let Ok(msg) = Message::method(&conn.path, DEVICE, c"Disconnect") {
                let _ = self.bus.send(msg);
            }
            let _ = self.bus.read(0);
        }
    }
}
