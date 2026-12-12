use crate::{SerialPortInfo, SerialPortType, UsbPortInfo};
use std::cell::RefCell;
use std::io;
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle, RawHandle};
use std::ptr::{null, null_mut};

type Guid = [u32; 4];
#[repr(C)]
#[derive(Default)]
struct Device {
    size: u32,
    class: Guid,
    instance: u32,
    reserved: usize,
}
const _: () = assert!(size_of::<Device>() == 24 + size_of::<usize>());

#[link(name = "setupapi")]
unsafe extern "system" {
    fn SetupDiClassGuidsFromNameW(
        name: *const u16,
        guids: *mut Guid,
        capacity: u32,
        count: *mut u32,
    ) -> i32;
    fn SetupDiGetClassDevsW(
        class: *const Guid,
        filter: *const u16,
        window: isize,
        flags: u32,
    ) -> isize;
    fn SetupDiDestroyDeviceInfoList(list: isize) -> i32;
    fn SetupDiEnumDeviceInfo(list: isize, index: u32, device: *mut Device) -> i32;
    fn SetupDiOpenDevRegKey(
        list: isize,
        device: *const Device,
        scope: u32,
        profile: u32,
        kind: u32,
        access: u32,
    ) -> isize;
    fn SetupDiGetDeviceRegistryPropertyW(
        list: isize,
        device: *const Device,
        property: u32,
        kind: *mut u32,
        bytes: *mut u8,
        size: u32,
        needed: *mut u32,
    ) -> i32;
    fn SetupDiGetDeviceInstanceIdW(
        list: isize,
        device: *const Device,
        name: *mut u16,
        size: u32,
        needed: *mut u32,
    ) -> i32;
}
#[link(name = "cfgmgr32")]
unsafe extern "system" {
    fn CM_Get_DevNode_Status(status: *mut u32, problem: *mut u32, device: u32, flags: u32) -> u32;
    fn CM_Get_Parent(parent: *mut u32, device: u32, flags: u32) -> u32;
    fn CM_Get_Device_IDW(device: u32, name: *mut u16, size: u32, flags: u32) -> u32;
}
#[link(name = "advapi32")]
unsafe extern "system" {
    fn RegNotifyChangeKeyValue(
        key: isize,
        subtree: i32,
        filter: u32,
        event: RawHandle,
        asynchronous: i32,
    ) -> i32;
    fn RegCloseKey(key: isize) -> i32;
    fn RegOpenKeyExW(
        root: isize,
        path: *const u16,
        options: u32,
        access: u32,
        key: *mut isize,
    ) -> i32;
    fn RegQueryValueExW(
        key: isize,
        name: *const u16,
        reserved: *mut u32,
        kind: *mut u32,
        data: *mut u8,
        size: *mut u32,
    ) -> i32;
    fn RegEnumValueW(
        key: isize,
        index: u32,
        name: *mut u16,
        length: *mut u32,
        reserved: *mut u32,
        kind: *mut u32,
        data: *mut u8,
        size: *mut u32,
    ) -> i32;
}

struct Devices(isize);
impl Drop for Devices {
    fn drop(&mut self) {
        unsafe {
            SetupDiDestroyDeviceInfoList(self.0);
        }
    }
}
struct Key(isize);
impl Drop for Key {
    fn drop(&mut self) {
        unsafe {
            RegCloseKey(self.0);
        }
    }
}

fn text(s: &[u16]) -> String {
    let end = s.iter().rposition(|&v| v != 0).map_or(0, |i| i + 1);
    String::from_utf16_lossy(&s[..end])
}

// USB IDs use '&' and FTDI paths use '+'. For composite boards only the
// parent's serial is stable across changes to the attached USB interface.
fn usb_id(id: &str, parent: impl FnOnce() -> Option<String>) -> Option<UsbPortInfo> {
    fn fields(id: &str) -> Option<(&str, &str, &str)> {
        let (_, tail) = id.split_once("VID_")?;
        let sep = tail.get(4..9)?;
        if !matches!(sep, "&PID_" | "+PID_") {
            return None;
        }
        Some((tail.get(..4)?, tail.get(9..13)?, tail.get(13..)?))
    }
    fn interface(tail: &str) -> Option<&str> {
        tail.strip_prefix("&MI_")
            .or_else(|| tail.strip_prefix("+MI_"))?
            .get(..2)
    }
    let (mut vid, mut pid, mut tail) = fields(id)?;
    let parent_id;
    if interface(tail).is_some_and(|s| u8::from_str_radix(s, 16).is_ok()) {
        parent_id = parent()?;
        (vid, pid, tail) = fields(&parent_id)?;
    }
    if interface(tail).is_some() {
        tail = &tail[6..];
    }
    let serial_number = tail.strip_prefix(['\\', '+']).map(|s| {
        s.split(|c: char| !c.is_alphanumeric() && !matches!(c, '-' | ':' | '_' | '\u{ff3f}'))
            .next()
            .unwrap_or_default()
            .to_owned()
    });
    Some(UsbPortInfo {
        vid: u16::from_str_radix(vid, 16).ok()?,
        pid: u16::from_str_radix(pid, 16).ok()?,
        serial_number,
        manufacturer: None,
        product: None,
    })
}

const HKLM: isize = 0x80000002u32 as i32 as isize;
const KEY_READ: u32 = 0x20019;
const REG_SZ: u32 = 1;

impl Device {
    fn port_name(&self, list: &Devices) -> String {
        // SAFETY: this device belongs to list. The value name is terminated
        // and the registry receives the capacity in bytes.
        unsafe {
            let key = SetupDiOpenDevRegKey(list.0, self, 1, 0, 1, KEY_READ);
            if key == -1 {
                return String::new();
            }
            let key = Key(key);
            let mut buf = [0u16; 260];
            let mut size = size_of_val(&buf) as u32;
            let mut kind = 0;
            if RegQueryValueExW(
                key.0,
                b"PortName\0".map(u16::from).as_ptr(),
                null_mut(),
                &mut kind,
                buf.as_mut_ptr().cast(),
                &mut size,
            ) != 0
                || kind != REG_SZ
                || !size.is_multiple_of(2)
            {
                return String::new();
            }
            text(&buf)
        }
    }

    fn property(&self, list: &Devices, property: u32) -> Option<String> {
        let mut buf = [0u16; 130];
        let mut kind = 0;
        // Preserve the original 260-byte property limit and strip INF prefixes.
        if unsafe {
            SetupDiGetDeviceRegistryPropertyW(
                list.0,
                self,
                property,
                &mut kind,
                buf.as_mut_ptr().cast(),
                size_of_val(&buf) as u32,
                null_mut(),
            )
        } == 0
            || kind != REG_SZ
        {
            return None;
        }
        let start = buf
            .iter()
            .rposition(|&x| x == b';' as u16)
            .map_or(0, |i| i + 1);
        Some(text(&buf[start..]))
    }

    fn usb(&self, list: &Devices) -> Option<UsbPortInfo> {
        let mut buf = [0u16; 200];
        // SAFETY: the two instance ID queries take character counts and
        // both buffers reserve space for a trailing NUL.
        let id = if unsafe {
            SetupDiGetDeviceInstanceIdW(list.0, self, buf.as_mut_ptr(), 199, null_mut())
        } != 0
        {
            // Non-USB ports need no owned copy of their instance ID.
            if !buf.windows(4).any(|unit| unit == b"VID_".map(u16::from)) {
                return None;
            }
            text(&buf)
        } else {
            self.property(list, 1)? // SPDRP_HARDWAREID
        };
        let mut info = usb_id(&id, || {
            let mut parent = 0;
            let mut buf = [0u16; 260];
            unsafe {
                if CM_Get_Parent(&mut parent, self.instance, 0) != 0
                    || CM_Get_Device_IDW(parent, buf.as_mut_ptr(), 259, 0) != 0
                {
                    return None;
                }
            }
            Some(text(&buf))
        })?;
        info.manufacturer = self.property(list, 11); // SPDRP_MFG
        info.product = self.property(list, 12); // SPDRP_FRIENDLYNAME
        Some(info)
    }
}

fn scan(class: &Guid, ports: &mut Vec<SerialPortInfo>) {
    // SAFETY: DIGCF_PRESENT, no enumerator or parent window. Entries are
    // consumed before releasing the owning device information set.
    let list = unsafe { SetupDiGetClassDevsW(class, null(), 0, 2) };
    if list == -1 {
        return;
    }
    let list = Devices(list);
    for index in 0.. {
        let mut device = Device {
            size: size_of::<Device>() as u32,
            ..Default::default()
        };
        if unsafe { SetupDiEnumDeviceInfo(list.0, index, &mut device) } == 0 {
            break;
        }
        let (mut status, mut problem) = (0, 0);
        if unsafe { CM_Get_DevNode_Status(&mut status, &mut problem, device.instance, 0) } != 0
            || problem != 0
        {
            continue;
        }
        let port_name = device.port_name(&list);
        if !port_name.starts_with("LPT") {
            ports.push(SerialPortInfo {
                port_name,
                port_type: device
                    .usb(&list)
                    .map_or(SerialPortType::Unknown, SerialPortType::UsbPort),
            });
        }
    }
}

// Some virtual COM ports appear only under SERIALCOMM. Match the old
// count gate so an overlapping registry entry cannot change associations.
fn registry_ports(ports: &mut Vec<SerialPortInfo>) {
    let mut key = 0;
    let path = b"HARDWARE\\DEVICEMAP\\SERIALCOMM\0".map(u16::from);
    if unsafe { RegOpenKeyExW(HKLM, path.as_ptr(), 0, KEY_READ, &mut key) } != 0 {
        return;
    }
    let key = Key(key);
    let mut names = std::collections::HashSet::new();
    for index in 0.. {
        let mut name = [0u16; 260];
        let mut value = [0u16; 260];
        let mut len = name.len() as u32;
        let mut size = size_of_val(&value) as u32;
        let mut kind = 0;
        // SAFETY: the value name length is in characters, data size in bytes.
        if unsafe {
            RegEnumValueW(
                key.0,
                index,
                name.as_mut_ptr(),
                &mut len,
                null_mut(),
                &mut kind,
                value.as_mut_ptr().cast(),
                &mut size,
            )
        } != 0
            || kind != REG_SZ
            || !size.is_multiple_of(2)
        {
            break;
        }
        names.insert(text(&value[..size as usize / 2]));
    }
    if names.len() > ports.len() {
        for p in ports.iter() {
            names.remove(&p.port_name);
        }
        ports.extend(names.into_iter().map(|port_name| SerialPortInfo {
            port_name,
            port_type: SerialPortType::Unknown,
        }));
    }
}

#[link(name = "kernel32")]
unsafe extern "system" {
    fn CreateEventW(
        attributes: *const (),
        manual: i32,
        initial: i32,
        name: *const u16,
    ) -> RawHandle;
    fn WaitForSingleObject(event: RawHandle, millis: u32) -> u32;
}

// SetupDiClassGuidsFromNameW scans the installed setup classes. Reuse
// only the class IDs, never the device list. On Windows 7 an asynchronous
// registry notification belongs to the calling thread, just like this cache.
struct Classes {
    _key: Key,
    changed: OwnedHandle,
    ids: [Guid; 2],
}

impl Classes {
    fn watch() -> Option<Self> {
        const KEY_NOTIFY: u32 = 0x10;
        const NAME_AND_LAST_SET: u32 = 1 | 4;
        let path = b"SYSTEM\\CurrentControlSet\\Control\\Class\0".map(u16::from);
        let mut key = 0;
        // Arm before looking up the names so a simultaneous installation
        // also invalidates the next scan. Keep both handles until invalidation.
        unsafe {
            if RegOpenKeyExW(HKLM, path.as_ptr(), 0, KEY_NOTIFY, &mut key) != 0 {
                return None;
            }
            let key = Key(key);
            let event = CreateEventW(null(), 1, 0, null());
            if event.is_null() {
                return None;
            }
            let changed = OwnedHandle::from_raw_handle(event);
            if RegNotifyChangeKeyValue(key.0, 1, NAME_AND_LAST_SET, event, 1) != 0 {
                return None;
            }
            Some(Self {
                _key: key,
                changed,
                ids: [[0; 4]; 2],
            })
        }
    }

    fn current(&self) -> bool {
        const WAIT_TIMEOUT: u32 = 258;
        // Poll without blocking. Both a notification and a wait error
        // force fresh lookups.
        unsafe { WaitForSingleObject(self.changed.as_raw_handle(), 0) == WAIT_TIMEOUT }
    }
}

thread_local! {
    static CLASSES: RefCell<Option<Classes>> = const { RefCell::new(None) };
}

fn scan_classes(ports: &mut Vec<SerialPortInfo>, cache: &mut Option<Classes>) -> io::Result<()> {
    if let Some(classes) = cache.as_ref().filter(|c| c.current()) {
        for guid in &classes.ids {
            scan(guid, ports);
        }
        return Ok(());
    }
    *cache = None;
    let mut watch = Classes::watch();
    let classes = [b"Ports\0".map(u16::from), b"Modem\0".map(u16::from)];
    for (index, name) in classes.into_iter().enumerate() {
        // A single class GUID is typical. Use the stack for this case and
        // still honor any additional classes registered by drivers.
        let mut single = [[0; 4]; 1];
        let mut extra = Vec::new();
        let mut guids = &mut single[..];
        let mut count = 0;
        loop {
            let capacity = guids.len() as u32;
            // SAFETY: name is terminated and capacity counts GUIDs.
            let ok = unsafe {
                SetupDiClassGuidsFromNameW(name.as_ptr(), guids.as_mut_ptr(), capacity, &mut count)
            };
            if count > capacity {
                extra.resize(count as usize, [0; 4]);
                guids = &mut extra;
                continue;
            }
            if ok == 0 {
                return Err(io::Error::other(
                    "Unable to determine number of Ports GUIDs",
                ));
            }
            break;
        }
        // Unusual driver registrations can return zero or multiple IDs
        // per name. Enumerate them all and skip caching in that case.
        if count != 1 {
            watch = None;
        } else if let Some(classes) = &mut watch {
            classes.ids[index] = guids[0];
        }
        for guid in &guids[..count as usize] {
            scan(guid, ports);
        }
    }
    *cache = watch;
    Ok(())
}

pub fn available_ports() -> io::Result<Vec<SerialPortInfo>> {
    let mut ports = Vec::new();
    CLASSES.with(|cache| scan_classes(&mut ports, &mut cache.borrow_mut()))?;
    registry_ports(&mut ports);
    Ok(ports)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn stale_class_ids_are_discarded_before_a_rescan() {
        #[link(name = "kernel32")]
        unsafe extern "system" {
            fn SetEvent(handle: RawHandle) -> i32;
        }

        // Signal our own event to simulate an installer, without touching
        // device configuration or writing to the registry.
        let Some(mut watch) = Classes::watch() else {
            // Access-restricted hosts must still support uncached scans.
            available_ports().unwrap();
            return;
        };
        watch.ids = [[u32::MAX; 4]; 2];
        assert_ne!(unsafe { SetEvent(watch.changed.as_raw_handle()) }, 0);
        assert!(!watch.current());
        let mut cache = Some(watch);
        scan_classes(&mut Vec::new(), &mut cache).unwrap();
        if let Some(updated) = cache {
            assert_ne!(updated.ids, [[u32::MAX; 4]; 2]);
        }
    }

    #[test]
    fn stable_usb_identity() {
        let id = usb_id(r"USB\VID_16C0&PID_0486&MI_00\6&001", || {
            Some(r"USB\VID_16C0&PID_0486\Board:01-A_2".into())
        })
        .unwrap();
        assert_eq!(
            (id.vid, id.pid, id.serial_number.as_deref()),
            (0x16c0, 0x0486, Some("Board:01-A_2"))
        );
        assert!(usb_id(r"USB\VID_16C0&PID_0486&MI_00\6&001", || None).is_none());
        let id = usb_id(r"FTDIBUS\VID_0403+PID_6001+A123\0000", || unreachable!()).unwrap();
        assert_eq!(id.serial_number.as_deref(), Some("A123"));
        assert!(usb_id("VID_1234&PID_00", || None).is_none());
    }
}
