//! BlueZ calls and property decoding on the private system bus.
#[path = "../../../../deadlib-os/src/dbus.rs"]
mod shared;
pub(super) use shared::{Bus, Iter, Message};
use shared::{Error, Ptr, RawIter, Str, check, dbus_message_iter_get_basic};
use std::ffi::{CStr, c_int};
use std::ptr::null;

const NO_MESSAGE: &str = "Bluetooth D-Bus error";
const ALLOCATION_FAILED: &str = "Bluetooth D-Bus allocation failed";
const DISCONNECTED: &str = "Bluetooth D-Bus disconnected";

unsafe extern "C" {
    fn dbus_bus_add_match(bus: Ptr, rule: Str, error: *mut Error);
    fn dbus_connection_send(bus: Ptr, msg: Ptr, serial: *mut u32) -> c_int;
    fn dbus_message_get_reply_serial(msg: Ptr) -> u32;
    fn dbus_message_get_type(msg: Ptr) -> c_int;
    fn dbus_message_iter_get_fixed_array(i: *mut RawIter, out: Ptr, n: *mut c_int);
}

impl Bus {
    pub fn open() -> Result<Self, String> {
        const SYSTEM_BUS: i32 = 1;
        let bus = Self::private(SYSTEM_BUS)?;
        let mut error = Error::new();
        // SAFETY: the private system connection is live and the rule is static.
        unsafe {
            dbus_bus_add_match(bus.0,c"type='signal',sender='org.bluez',interface='org.freedesktop.DBus.Properties',member='PropertiesChanged',path_namespace='/org/bluez'".as_ptr(),&mut error);
            if !error.name.is_null() {
                return Err(error.text());
            }
        }
        Ok(bus)
    }
    pub fn call(&self, msg: Message) -> Result<Message, String> {
        self.request(msg, 10000)
    }
    pub fn send(&self, msg: Message) -> Result<u32, String> {
        let mut serial = 0;
        check(unsafe { dbus_connection_send(self.0, msg.0, &mut serial) })?;
        Ok(serial)
    }
}

impl Message {
    pub fn method(path: &CStr, iface: &CStr, method: &CStr) -> Result<Self, String> {
        Self::new_call(c"org.bluez", path, iface, method)
    }
    pub fn power_on(path: &CStr) -> Result<Self, String> {
        let mut msg = Self::method(path, c"org.freedesktop.DBus.Properties", c"Set")?;
        msg.append(|root| {
            root.string(super::ADAPTER)?;
            root.string(c"Powered")?;
            root.container(b'v', Some(c"b"), |v| v.boolean(true))
        })?;
        Ok(msg)
    }
    pub fn filter(mut self, uuid: &CStr) -> Result<Self, String> {
        self.append(|root| {
            root.container(b'a', Some(c"{sv}"), |array| {
                array.property(c"UUIDs", c"as", |v| {
                    v.container(b'a', Some(c"s"), |a| a.string(uuid))
                })?;
                array.property(c"DuplicateData", c"b", |v| v.boolean(true))?;
                array.property(c"Transport", c"s", |v| v.string(c"auto"))
            })
        })?;
        Ok(self)
    }
    pub fn reply(&self) -> (u32, bool) {
        unsafe {
            (
                dbus_message_get_reply_serial(self.0),
                dbus_message_get_type(self.0) == 2,
            )
        }
    }
    pub fn changed_path(&self) -> Option<&CStr> {
        self.signal_path(c"org.freedesktop.DBus.Properties", c"PropertiesChanged")
    }
}

impl<'a> Iter<'a> {
    pub fn items(self) -> impl Iterator<Item = Self> {
        let mut cursor = self.child(b'a');
        std::iter::from_fn(move || {
            let mut item = cursor?;
            if item.kind() == 0 {
                return None;
            }
            cursor = Some(item.next());
            Some(item)
        })
    }
    pub fn dict(self) -> impl Iterator<Item = (&'a CStr, Self)> {
        self.items().filter_map(|v| {
            let entry = v.child(b'e')?;
            let key = entry.text()?;
            let value = entry.next();
            Some((key, value.child(b'v').unwrap_or(value)))
        })
    }
    pub fn get(self, key: &CStr) -> Option<Self> {
        self.dict().find(|(k, _)| *k == key).map(|(_, v)| v)
    }
    pub fn boolean(mut self) -> Option<bool> {
        if self.kind() != b'b' {
            return None;
        }
        let mut v = 0i32;
        unsafe {
            dbus_message_iter_get_basic(&mut self.0, (&mut v as *mut i32).cast());
        }
        Some(v != 0)
    }
    pub fn bytes(self) -> Option<&'a [u8]> {
        let mut values = self.array_of(b'y')?;
        let mut ptr: *const u8 = null();
        let mut n = 0;
        unsafe {
            dbus_message_iter_get_fixed_array(
                &mut values.0,
                (&mut ptr as *mut *const u8).cast(),
                &mut n,
            );
            Some(if n == 0 {
                &[]
            } else {
                std::slice::from_raw_parts(ptr, n as usize)
            })
        }
    }
}
