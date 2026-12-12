//! Desktop WinRT. One system-wide watcher covers all radios. Windows 7
//! builds omit this entire module and its runtimeobject imports.
#[path = "windows/rt.rs"]
mod rt;
use super::*;
use rt::{Apartment, Async, Com, FAIL, Guid, HString};

pub(super) struct Radio {
    sub: Subscription,
    inbox: Inbox,
    connections: Vec<Connection>,
    watcher: Com,
    received: Option<i64>,
}
fn error(hr: i32) -> String {
    format!("Bluetooth: {}", std::io::Error::from_raw_os_error(hr))
}
// Retain the immutable query and factory across unavailable-adapter retries.
// DeviceInformation is enumerated afresh on every retry. Drop the apartment
// last, after all interface pointers owned by this thread have been released.
struct AdapterQuery {
    devices: Com,
    selector: HString,
    _apartment: Apartment,
}
#[derive(Default)]
pub(super) struct Environment(Option<AdapterQuery>);

fn adapters(env: &mut Environment) -> rt::Result<u32> {
    // SAFETY: IBluetoothAdapterStatics.GetDeviceSelector and
    // IDeviceInformationStatics.FindAllAsyncAqsFilter return a collection.
    unsafe {
        if env.0.is_none() {
            let apartment = Apartment::new()?;
            let adapters = Com::factory(
                "Windows.Devices.Bluetooth.BluetoothAdapter",
                0x8b02fb6aac4c474186618eab7d17ea9f,
            )?;
            let devices = Com::factory(
                "Windows.Devices.Enumeration.DeviceInformation",
                0xc17f100e3a464a788013769dc9b97390,
            )?;
            let selector = adapters.get(6)?;
            env.0 = Some(AdapterQuery {
                devices,
                selector,
                _apartment: apartment,
            });
        }
        let query = env.0.as_ref().ok_or(FAIL)?;
        let operation = Async::start(
            query.devices.find_all(&query.selector)?,
            0x4a458732527e5c739a68a73da370f782,
            CONNECT_TIMEOUT,
        )?;
        operation.wait()?.object(8)?.size()
    }
}
fn watcher() -> rt::Result<Com> {
    let watcher =
        Com::activate("Windows.Devices.Bluetooth.Advertisement.BluetoothLEAdvertisementWatcher")?
            .query(0xa6ac336ff3d342978d6cc81ea6623f40)?;
    // SAFETY: active scanning on IBluetoothLEAdvertisementWatcher, extended
    // advertisements where IBluetoothLEAdvertisementWatcher2 is present.
    unsafe {
        watcher.set(12, 1i32)?;
        if let Ok(v2) = watcher.query(0x01bf26bcb164580590a3e8a7997ff225) {
            let _ = v2.set(7, true);
        }
    }
    Ok(watcher)
}
impl Radio {
    pub(super) fn open(
        env: &mut Environment,
        sub: Subscription,
        inbox: Inbox,
    ) -> Result<Self, String> {
        if adapters(env).map_err(error)? == 0 {
            return Err("No Bluetooth adapter found".into());
        }
        Ok(Self {
            sub,
            inbox,
            connections: Vec::new(),
            watcher: watcher().map_err(error)?,
            received: None,
        })
    }
}
impl Drop for Radio {
    fn drop(&mut self) {
        let _ = self.scan(false);
    }
}
impl Backend for Radio {
    fn scan(&mut self, enabled: bool) -> Result<(), String> {
        // SAFETY: IBluetoothLEAdvertisementWatcher. Software filtering also
        // admits matching scan responses without an advertised service list.
        unsafe {
            if !enabled {
                if let Some(token) = self.received.take() {
                    let _ = self.watcher.action(18);
                    let _ = self.watcher.set(20, token);
                }
            } else if self.received.is_none() {
                let cache = Mutex::new(Vec::new());
                let sub = self.sub;
                let inbox = self.inbox.clone();
                let token = self
                    .watcher
                    .listen(19, 0x90eb4ecad4655ea0a61c033c8c5ecef2, move |_, args| {
                        if let Some(args) = args {
                            let _ = advertisement(args, sub, &cache, &inbox);
                        }
                    })
                    .map_err(error)?;
                self.received = Some(token);
                self.watcher.action(17).map_err(error)?;
            }
        }
        Ok(())
    }
    fn connect(&mut self, id: &str, token: u64) {
        match Connection::start(id, token, self.sub, self.inbox.clone()) {
            Ok(c) => self.connections.push(c),
            Err(_) => self.inbox.send(Signal::Lost(token)),
        }
    }
    fn disconnect(&mut self, token: u64) {
        self.connections.retain(|c| c.token != token);
    }
    fn wait(&mut self) -> Result<(), String> {
        let until = Instant::now() + SCAN_POLL_INTERVAL;
        while let Some(left) = until.checked_duration_since(Instant::now()) {
            if let Some(c) = self.connections.iter_mut().find(|c| c.pending.is_some()) {
                match c.advance() {
                    Ok(true) => continue,
                    Ok(false) => {}
                    Err(_) => {
                        c.pending = None;
                        self.inbox.send(Signal::Lost(c.token));
                    }
                }
            }
            thread::park_timeout(left);
        }
        Ok(())
    }
}
struct Advertisement {
    address: u64,
    label: String,
    complete: bool,
}
fn id(address: u64) -> String {
    let [_, _, a, b, c, d, e, f] = address.to_be_bytes();
    format!("{a:02X}:{b:02X}:{c:02X}:{d:02X}:{e:02X}:{f:02X}")
}
fn advertisement(
    args: &Com,
    sub: Subscription,
    cache: &Mutex<Vec<Advertisement>>,
    inbox: &Inbox,
) -> rt::Result<()> {
    // SAFETY: Received supplies IBluetoothLEAdvertisementReceivedEventArgs.
    // ServiceUuids is IVector<Guid>, DataSections is a vector of sections.
    unsafe {
        let address = args.get::<u64>(7)?;
        let ad = args.object(10)?;
        let services = ad.object(10)?;
        let matched =
            (0..services.size()?).any(|i| services.guid(i) == Ok(Guid::new(sub.service.as_u128())));
        if !matched && args.get::<i32>(8)? != 4 {
            return Ok(());
        }
        let mut cache = cache
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let index = cache.iter().position(|a| a.address == address);
        if !matched && index.is_none_or(|i| i >= 1024) {
            return Ok(());
        }
        let mut complete = false;
        let mut label = None;
        if let Ok(sections) = ad.object(12) {
            for i in 0..sections.size()? {
                let section = sections.at(i)?;
                let kind = section.get::<u8>(6)?;
                if kind == 9 || (kind == 8 && label.is_none()) {
                    let data = section.object(8)?;
                    if let Ok(raw) = std::str::from_utf8(data.bytes()?)
                        && let Some(s) = name(Some(raw.trim_end_matches('\0')), None)
                    {
                        complete = kind == 9;
                        label = Some(s.to_owned());
                    }
                }
            }
        }
        let label = label.or_else(|| {
            let s = ad.get::<HString>(8).ok()?.text();
            name(None, Some(&s)).map(str::to_owned)
        });
        if let Some(i) = index {
            let old = &mut cache[i];
            if old.complete && !complete {
                return Ok(());
            }
            old.complete |= complete;
            if let Some(label) = label
                && old.label != label
            {
                old.label.clone_from(&label);
                inbox.send(Signal::Found(id(address), label));
            }
        } else {
            let label = label.unwrap_or_else(|| sub.unnamed_device_label.into());
            cache.push(Advertisement {
                address,
                label: label.clone(),
                complete,
            });
            inbox.send(Signal::Found(id(address), label));
        }
    }
    Ok(())
}

enum Stage {
    Device,
    Services,
    Characteristics(bool),
    Subscribe,
}
struct Connection {
    token: u64,
    inbox: Inbox,
    target: Guid,
    pending: Option<Async>,
    stage: Stage,
    deadline: Instant,
    device: Option<Com>,
    disconnected: Option<i64>,
    services: Option<Com>,
    index: u32,
    service: Option<Com>,
    characteristic: Option<(Com, i64)>,
}
impl Connection {
    fn start(id: &str, token: u64, sub: Subscription, inbox: Inbox) -> rt::Result<Self> {
        let address = u64::from_str_radix(&id.replace(':', ""), 16).map_err(|_| FAIL)?;
        let factory = Com::factory(
            "Windows.Devices.Bluetooth.BluetoothLEDevice",
            0xc8cf1a19f0b64bf0868941303de2d9f4,
        )?;
        // SAFETY: IBluetoothLEDeviceStatics.FromBluetoothAddressAsync.
        let op = unsafe {
            Async::start(
                factory.with(7, address)?,
                0x9156b79fc54a52778f8bd2cc43c7e004,
                CONNECT_TIMEOUT,
            )?
        };
        Ok(Self {
            token,
            inbox,
            target: Guid::new(sub.characteristic.as_u128()),
            pending: Some(op),
            stage: Stage::Device,
            deadline: Instant::now() + CONNECT_TIMEOUT,
            device: None,
            disconnected: None,
            services: None,
            index: 0,
            service: None,
            characteristic: None,
        })
    }

    fn next_service(&mut self, cached: bool) -> rt::Result<()> {
        // SAFETY: IGattDeviceService3.GetCharacteristicsWithCacheModeAsync.
        // On a slow uncached query retry with the OS cache, as before.
        unsafe {
            let services = self.services.as_ref().ok_or(FAIL)?;
            if !cached {
                if self.index >= services.size()? {
                    return Err(FAIL);
                }
                self.service = Some(services.at(self.index)?);
                self.index += 1;
            }
            let s = self
                .service
                .as_ref()
                .ok_or(FAIL)?
                .query(0xb293a9500c53437ca9b35c3210c6e569)?;
            self.pending = Some(Async::start(
                s.with(12, i32::from(!cached))?,
                0xd6a154751e725c5698e888f4bc3e0313,
                Duration::from_secs(5),
            )?);
            self.stage = Stage::Characteristics(cached);
        }
        Ok(())
    }
    fn advance(&mut self) -> rt::Result<bool> {
        if Instant::now() >= self.deadline {
            return Err(rt::TIMEOUT);
        }
        let pending = self.pending.as_ref().ok_or(FAIL)?;
        let op = match pending.finish() {
            Ok(None) => return Ok(false),
            Err(rt::TIMEOUT) if matches!(self.stage, Stage::Characteristics(false)) => {
                self.next_service(true)?;
                return Ok(true);
            }
            result => result?.ok_or(FAIL)?,
        };
        let token = self.token;
        // SAFETY: each stage owns the matching IAsyncOperation<T>. GetResults
        // yields a WinRT object except for the final GattCommunicationStatus.
        unsafe {
            match self.stage {
                Stage::Device => {
                    let device = op.object(8)?;
                    let inbox = self.inbox.clone();
                    self.disconnected = Some(device.listen(
                        16,
                        0xa90661e2372e5d1ebbbbb8a2ce0e7c4d,
                        move |sender, _| {
                            if sender.get::<i32>(9) == Ok(0) {
                                inbox.send(Signal::Lost(token));
                            }
                        },
                    )?);
                    let v3 = device.query(0xaee9e49344ac40dcaf33b2c13c01ca46)?;
                    self.device = Some(device);
                    self.pending = Some(Async::start(
                        v3.with(9, 1i32)?,
                        0x74ab0892a6315d6cb1b4bd2e1a741a9b,
                        CONNECT_TIMEOUT,
                    )?);
                    self.stage = Stage::Services;
                }
                Stage::Services => {
                    let result = op.object(8)?;
                    if result.get::<i32>(6)? != 0 {
                        return Err(FAIL);
                    }
                    self.deadline = Instant::now() + CONNECT_TIMEOUT;
                    self.services = Some(result.object(8)?);
                    self.next_service(false)?;
                }
                Stage::Characteristics(_) => {
                    if let Ok(result) = op.object(8)
                        && result.get::<i32>(6)? == 0
                    {
                        let list = result.object(8)?;
                        for i in 0..list.size()? {
                            let ch = list.at(i)?;
                            let flags = ch.get::<u32>(7)?;
                            if flags & 8 == 0 || ch.get::<Guid>(11)? != self.target {
                                continue;
                            }
                            let inbox = self.inbox.clone();
                            let changed = ch.listen(
                                20,
                                0xc1f420f662925760a2c99ddf98683cfc,
                                move |_, args| {
                                    if let Some(args) = args
                                        && let Ok(buffer) = args.object(6)
                                        && let Ok(value) = buffer.bytes()
                                    {
                                        inbox.value(token, value);
                                    }
                                },
                            )?;
                            self.characteristic = Some((ch, changed));
                            let config = if flags & 16 != 0 { 2i32 } else { 1i32 };
                            let write = self.characteristic.as_ref().unwrap().0.with(19, config)?;
                            self.pending = Some(Async::start(
                                write,
                                0x2154117a978d59db99cf6b690cb3389b,
                                CONNECT_TIMEOUT,
                            )?);
                            self.deadline = Instant::now() + CONNECT_TIMEOUT;
                            self.stage = Stage::Subscribe;
                            self.services = None;
                            return Ok(true);
                        }
                    }
                    self.next_service(false)?;
                }
                Stage::Subscribe => {
                    if op.get::<i32>(8)? != 0 {
                        return Err(FAIL);
                    }
                    let label = self
                        .device
                        .as_ref()
                        .and_then(|d| d.get::<HString>(7).ok())
                        .and_then(|s| name(Some(&s.text()), None).map(str::to_owned));
                    self.pending = None;
                    self.inbox.send(Signal::Ready(token, label));
                }
            }
        }
        Ok(true)
    }
}
impl Drop for Connection {
    fn drop(&mut self) {
        self.pending = None;
        // SAFETY: revoke both tokens on the same objects that issued them.
        unsafe {
            if let Some((ch, changed)) = self.characteristic.take() {
                let _ = ch.set(21, changed);
            }
            if let Some(service) = self.service.take() {
                service.close();
            }
            if let Some(device) = self.device.take() {
                if let Some(token) = self.disconnected {
                    let _ = device.set(17, token);
                }
                device.close();
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn address_matches_saved_windows_ids() {
        assert_eq!(id(0x012345abcdef), "01:23:45:AB:CD:EF");
    }
    #[test]
    #[ignore = "requires desktop WinRT Bluetooth support"]
    fn enumerate_and_register_without_scanning() {
        let mut env = Environment::default();
        println!("adapter count: {}", adapters(&mut env).unwrap());
        let w = watcher().unwrap();
        unsafe {
            let token = w
                .listen(19, 0x90eb4ecad4655ea0a61c033c8c5ecef2, |_, _| {})
                .unwrap();
            w.set(20, token).unwrap();
        }
    }

    #[test]
    #[ignore = "requires desktop WinRT"]
    fn read_advertisement_uuid_and_notification_buffer() {
        let _apartment = Apartment::new().unwrap();
        let ad = Com::activate("Windows.Devices.Bluetooth.Advertisement.BluetoothLEAdvertisement")
            .unwrap()
            .query(0x066fb2b733d14e7d8367cf81d0f79653)
            .unwrap();
        let factory = Com::factory(
            "Windows.Storage.Streams.Buffer",
            0x71af914dc10f484bbc5014bc623b3a27,
        )
        .unwrap();
        unsafe {
            let ids = ad.object(10).unwrap();
            let id = Guid::new(0x12345678_9abc_def0_fedc_ba9876543210);
            ids.set(13, id).unwrap(); // IVector<Guid>.Append
            assert_eq!(ids.size().unwrap(), 1);
            assert!(ids.guid(0).unwrap() == id);
            let buf = factory.with(6, 3u32).unwrap();
            assert!(buf.bytes().unwrap().is_empty());
            buf.set(8, 3u32).unwrap();
            assert_eq!(buf.bytes().unwrap().len(), 3);
        }
    }
}
