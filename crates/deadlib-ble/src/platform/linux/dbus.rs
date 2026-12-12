//! Minimal libdbus interface. The private connection and its messages never
//! leave the worker thread. Iterators borrow the owning immutable message.
use std::ffi::{CStr, c_char, c_int, c_void};
use std::marker::PhantomData;
use std::ptr::null;

type Ptr = *mut c_void;
type Str = *const c_char;

// DBusMessageIter and DBusError are opaque but caller-allocated. Layouts
// from dbus-message.h and dbus-errors.h on 32- and 64-bit Linux.
#[derive(Clone, Copy, Default)]
#[repr(C)]
struct RawIter {
    prefix: [Ptr; 2],
    words: [u32; 12],
    suffix: [Ptr; 2],
}
#[derive(Default)]
#[repr(C)]
struct Error {
    name: Str,
    message: Str,
    flags: u32,
    padding: Ptr,
}

#[link(name = "libdbus-1.so.3", kind = "dylib", modifiers = "+verbatim")]
unsafe extern "C" {
    fn dbus_threads_init_default() -> c_int;
    fn dbus_error_init(error: *mut Error);
    fn dbus_error_free(error: *mut Error);
    fn dbus_bus_get_private(kind: c_int, error: *mut Error) -> Ptr;
    fn dbus_bus_add_match(bus: Ptr, rule: Str, error: *mut Error);
    fn dbus_connection_set_exit_on_disconnect(bus: Ptr, exit: c_int);
    fn dbus_connection_send_with_reply_and_block(
        bus: Ptr,
        msg: Ptr,
        ms: c_int,
        error: *mut Error,
    ) -> Ptr;
    fn dbus_connection_send(bus: Ptr, msg: Ptr, serial: *mut u32) -> c_int;
    fn dbus_connection_read_write(bus: Ptr, timeout: c_int) -> c_int;
    fn dbus_connection_pop_message(bus: Ptr) -> Ptr;
    fn dbus_connection_close(bus: Ptr);
    fn dbus_connection_unref(bus: Ptr);
    fn dbus_message_new_method_call(dest: Str, path: Str, iface: Str, method: Str) -> Ptr;
    fn dbus_message_unref(msg: Ptr);
    fn dbus_message_get_path(msg: Ptr) -> Str;
    fn dbus_message_get_reply_serial(msg: Ptr) -> u32;
    fn dbus_message_get_type(msg: Ptr) -> c_int;
    fn dbus_message_is_signal(msg: Ptr, iface: Str, name: Str) -> c_int;
    fn dbus_message_iter_init(msg: Ptr, i: *mut RawIter) -> c_int;
    fn dbus_message_iter_get_arg_type(i: *mut RawIter) -> c_int;
    fn dbus_message_iter_get_element_type(i: *mut RawIter) -> c_int;
    fn dbus_message_iter_recurse(i: *mut RawIter, out: *mut RawIter);
    fn dbus_message_iter_next(i: *mut RawIter) -> c_int;
    fn dbus_message_iter_get_basic(i: *mut RawIter, out: Ptr);
    fn dbus_message_iter_get_fixed_array(i: *mut RawIter, out: Ptr, n: *mut c_int);
    fn dbus_message_iter_init_append(msg: Ptr, i: *mut RawIter);
    fn dbus_message_iter_open_container(
        i: *mut RawIter,
        kind: c_int,
        sig: Str,
        out: *mut RawIter,
    ) -> c_int;
    fn dbus_message_iter_close_container(i: *mut RawIter, out: *mut RawIter) -> c_int;
    fn dbus_message_iter_append_basic(i: *mut RawIter, kind: c_int, value: *const c_void) -> c_int;
}
impl Error {
    fn new() -> Self {
        let mut e = Self::default();
        unsafe {
            dbus_error_init(&mut e);
        }
        e
    }
    fn text(&self) -> String {
        if self.message.is_null() {
            return "Bluetooth D-Bus error".into();
        }
        unsafe { CStr::from_ptr(self.message) }
            .to_string_lossy()
            .into_owned()
    }
}
impl Drop for Error {
    fn drop(&mut self) {
        unsafe {
            dbus_error_free(self);
        }
    }
}

pub struct Bus(Ptr);
impl Drop for Bus {
    fn drop(&mut self) {
        unsafe {
            dbus_connection_close(self.0);
            dbus_connection_unref(self.0);
        }
    }
}

impl Bus {
    pub fn open() -> Result<Self, String> {
        // SAFETY: private system bus. A bus failure must never exit the game.
        unsafe {
            check(dbus_threads_init_default())?;
            let mut error = Error::new();
            let ptr = dbus_bus_get_private(1, &mut error);
            if ptr.is_null() {
                return Err(error.text());
            }
            let bus = Self(ptr);
            dbus_connection_set_exit_on_disconnect(ptr, 0);
            dbus_bus_add_match(ptr,c"type='signal',sender='org.bluez',interface='org.freedesktop.DBus.Properties',member='PropertiesChanged',path_namespace='/org/bluez'".as_ptr(),&mut error);
            if !error.name.is_null() {
                return Err(error.text());
            }
            Ok(bus)
        }
    }
    pub fn call(&self, msg: Message) -> Result<Message, String> {
        let mut error = Error::new();
        let reply =
            unsafe { dbus_connection_send_with_reply_and_block(self.0, msg.0, 10000, &mut error) };
        if reply.is_null() {
            Err(error.text())
        } else {
            Ok(Message(reply))
        }
    }
    pub fn send(&self, msg: Message) -> Result<u32, String> {
        let mut serial = 0;
        check(unsafe { dbus_connection_send(self.0, msg.0, &mut serial) })?;
        Ok(serial)
    }
    pub fn read(&self, ms: i32) -> Result<(), String> {
        if unsafe { dbus_connection_read_write(self.0, ms) } == 0 {
            Err("Bluetooth D-Bus disconnected".into())
        } else {
            Ok(())
        }
    }
    pub fn pop(&self) -> Option<Message> {
        let ptr = unsafe { dbus_connection_pop_message(self.0) };
        (!ptr.is_null()).then(|| Message(ptr))
    }
}

fn check(result: i32) -> Result<(), String> {
    if result == 0 {
        Err("Bluetooth D-Bus allocation failed".into())
    } else {
        Ok(())
    }
}
pub struct Message(Ptr);
impl Drop for Message {
    fn drop(&mut self) {
        unsafe {
            dbus_message_unref(self.0);
        }
    }
}
impl Message {
    pub fn method(path: &CStr, iface: &CStr, method: &CStr) -> Result<Self, String> {
        let msg = unsafe {
            dbus_message_new_method_call(
                c"org.bluez".as_ptr(),
                path.as_ptr(),
                iface.as_ptr(),
                method.as_ptr(),
            )
        };
        if msg.is_null() {
            Err("Bluetooth D-Bus allocation failed".into())
        } else {
            Ok(Self(msg))
        }
    }
    pub fn power_on(path: &CStr) -> Result<Self, String> {
        let msg = Self::method(path, c"org.freedesktop.DBus.Properties", c"Set")?;
        let mut root = RawIter::default();
        unsafe {
            dbus_message_iter_init_append(msg.0, &mut root);
        }
        root.string(super::ADAPTER)?;
        root.string(c"Powered")?;
        root.container(b'v', Some(c"b"), RawIter::append_true)?;
        Ok(msg)
    }
    pub fn filter(self, uuid: &CStr) -> Result<Self, String> {
        let mut root = RawIter::default();
        unsafe {
            dbus_message_iter_init_append(self.0, &mut root);
        }
        root.container(b'a', Some(c"{sv}"), |array| {
            array.property(c"UUIDs", c"as", |v| {
                v.container(b'a', Some(c"s"), |a| a.string(uuid))
            })?;
            array.property(c"DuplicateData", c"b", RawIter::append_true)?;
            array.property(c"Transport", c"s", |v| v.string(c"auto"))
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
        unsafe {
            if dbus_message_is_signal(
                self.0,
                c"org.freedesktop.DBus.Properties".as_ptr(),
                c"PropertiesChanged".as_ptr(),
            ) == 0
            {
                return None;
            }
            let path = dbus_message_get_path(self.0);
            (!path.is_null()).then(|| CStr::from_ptr(path))
        }
    }
    pub fn args(&self) -> Iter<'_> {
        let mut i = RawIter::default();
        unsafe {
            dbus_message_iter_init(self.0, &mut i);
        }
        Iter(i, PhantomData)
    }
}
impl RawIter {
    fn container(
        &mut self,
        kind: u8,
        sig: Option<&CStr>,
        fill: impl FnOnce(&mut Self) -> Result<(), String>,
    ) -> Result<(), String> {
        let mut child = Self::default();
        check(unsafe {
            dbus_message_iter_open_container(
                self,
                kind.into(),
                sig.map_or(null(), CStr::as_ptr),
                &mut child,
            )
        })?;
        fill(&mut child)?;
        check(unsafe { dbus_message_iter_close_container(self, &mut child) })
    }
    fn property(
        &mut self,
        key: &CStr,
        sig: &CStr,
        fill: impl FnOnce(&mut Self) -> Result<(), String>,
    ) -> Result<(), String> {
        self.container(b'e', None, |e| {
            e.string(key)?;
            e.container(b'v', Some(sig), fill)
        })
    }
    fn append_true(&mut self) -> Result<(), String> {
        check(unsafe {
            dbus_message_iter_append_basic(self, b'b'.into(), (&1i32 as *const i32).cast())
        })
    }
    fn string(&mut self, s: &CStr) -> Result<(), String> {
        check(unsafe {
            dbus_message_iter_append_basic(self, b's'.into(), (&s.as_ptr() as *const Str).cast())
        })
    }
}

#[derive(Clone, Copy)]
pub struct Iter<'a>(RawIter, PhantomData<&'a Message>);
impl<'a> Iter<'a> {
    fn kind(&mut self) -> u8 {
        unsafe { dbus_message_iter_get_arg_type(&mut self.0) as u8 }
    }
    pub fn next(mut self) -> Self {
        if self.kind() != 0 {
            unsafe {
                dbus_message_iter_next(&mut self.0);
            }
        }
        self
    }
    fn child(mut self, kind: u8) -> Option<Self> {
        if self.kind() != kind {
            return None;
        }
        let mut out = RawIter::default();
        unsafe {
            dbus_message_iter_recurse(&mut self.0, &mut out);
        }
        Some(Self(out, PhantomData))
    }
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
    pub fn text(mut self) -> Option<&'a CStr> {
        if !matches!(self.kind(), b's' | b'o') {
            return None;
        }
        let mut s: Str = null();
        unsafe {
            dbus_message_iter_get_basic(&mut self.0, (&mut s as *mut Str).cast());
            Some(CStr::from_ptr(s))
        }
    }
    pub fn string(self) -> Option<&'a str> {
        self.text()?.to_str().ok()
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
    pub fn bytes(mut self) -> Option<&'a [u8]> {
        let mut values = self.child(b'a')?;
        if unsafe { dbus_message_iter_get_element_type(&mut self.0) } != i32::from(b'y') {
            return None;
        }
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
