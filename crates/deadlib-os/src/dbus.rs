//! Minimal libdbus interface. The private connection and its messages never
//! leave the worker thread. Iterators borrow the owning immutable message.
//! Included by the folder portal and BlueZ. Keep this private to those
//! two clients so other OS users never acquire a libdbus link requirement.
use super::{ALLOCATION_FAILED, DISCONNECTED, NO_MESSAGE};
use std::ffi::{CStr, c_char, c_int, c_void};
use std::marker::PhantomData;
use std::ptr::null;

pub(super) type Ptr = *mut c_void;
pub(super) type Str = *const c_char;

// DBusMessageIter and DBusError are opaque but caller-allocated. Layouts
// from dbus-message.h and dbus-errors.h on 32- and 64-bit Unix.
#[derive(Clone, Copy, Default)]
#[repr(C)]
pub(super) struct RawIter {
    prefix: [Ptr; 2],
    words: [u32; 12],
    suffix: [Ptr; 2],
}
#[derive(Default)]
#[repr(C)]
pub(super) struct Error {
    pub(super) name: Str,
    message: Str,
    flags: u32,
    padding: Ptr,
}

#[cfg_attr(
    target_os = "linux",
    link(name = "libdbus-1.so.3", kind = "dylib", modifiers = "+verbatim")
)]
#[cfg_attr(target_os = "freebsd", link(name = "dbus-1"))]
unsafe extern "C" {
    pub(super) fn dbus_threads_init_default() -> c_int;
    fn dbus_error_init(error: *mut Error);
    fn dbus_error_free(error: *mut Error);
    fn dbus_bus_get_private(kind: c_int, error: *mut Error) -> Ptr;
    fn dbus_connection_set_exit_on_disconnect(bus: Ptr, exit: c_int);
    fn dbus_connection_send_with_reply_and_block(
        bus: Ptr,
        msg: Ptr,
        ms: c_int,
        error: *mut Error,
    ) -> Ptr;
    fn dbus_connection_read_write(bus: Ptr, timeout: c_int) -> c_int;
    fn dbus_connection_pop_message(bus: Ptr) -> Ptr;
    fn dbus_connection_close(bus: Ptr);
    fn dbus_connection_unref(bus: Ptr);
    fn dbus_message_new_method_call(dest: Str, path: Str, iface: Str, method: Str) -> Ptr;
    fn dbus_message_unref(msg: Ptr);
    fn dbus_message_get_path(msg: Ptr) -> Str;
    fn dbus_message_is_signal(msg: Ptr, iface: Str, name: Str) -> c_int;
    fn dbus_message_iter_init(msg: Ptr, i: *mut RawIter) -> c_int;
    fn dbus_message_iter_get_arg_type(i: *mut RawIter) -> c_int;
    fn dbus_message_iter_get_element_type(i: *mut RawIter) -> c_int;
    fn dbus_message_iter_recurse(i: *mut RawIter, out: *mut RawIter);
    fn dbus_message_iter_next(i: *mut RawIter) -> c_int;
    pub(super) fn dbus_message_iter_get_basic(i: *mut RawIter, out: Ptr);
    fn dbus_message_iter_init_append(msg: Ptr, i: *mut RawIter);
    fn dbus_message_iter_open_container(
        i: *mut RawIter,
        kind: c_int,
        sig: Str,
        out: *mut RawIter,
    ) -> c_int;
    fn dbus_message_iter_abandon_container(i: *mut RawIter, child: *mut RawIter);
    fn dbus_message_iter_close_container(i: *mut RawIter, out: *mut RawIter) -> c_int;
    pub(super) fn dbus_message_iter_append_basic(
        i: *mut RawIter,
        kind: c_int,
        value: *const c_void,
    ) -> c_int;
}
impl Error {
    pub(super) fn new() -> Self {
        let mut e = Self::default();
        unsafe {
            dbus_error_init(&mut e);
        }
        e
    }
    pub(super) fn text(&self) -> String {
        if self.message.is_null() {
            return NO_MESSAGE.into();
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

pub struct Bus(pub(super) Ptr);
impl Drop for Bus {
    fn drop(&mut self) {
        unsafe {
            dbus_connection_close(self.0);
            dbus_connection_unref(self.0);
        }
    }
}

impl Bus {
    pub fn private(kind: c_int) -> Result<Self, String> {
        // SAFETY: private bus. A bus failure must never exit the game.
        unsafe {
            check(dbus_threads_init_default())?;
            let mut error = Error::new();
            let ptr = dbus_bus_get_private(kind, &mut error);
            if ptr.is_null() {
                return Err(error.text());
            }
            let bus = Self(ptr);
            dbus_connection_set_exit_on_disconnect(ptr, 0);
            Ok(bus)
        }
    }
    pub fn request(&self, msg: Message, timeout_ms: c_int) -> Result<Message, String> {
        let mut error = Error::new();
        let reply = unsafe {
            dbus_connection_send_with_reply_and_block(self.0, msg.0, timeout_ms, &mut error)
        };
        if reply.is_null() {
            Err(error.text())
        } else {
            Ok(Message(reply))
        }
    }
    pub fn read(&self, ms: i32) -> Result<(), String> {
        if unsafe { dbus_connection_read_write(self.0, ms) } == 0 {
            Err(DISCONNECTED.into())
        } else {
            Ok(())
        }
    }
    pub fn pop(&self) -> Option<Message> {
        let ptr = unsafe { dbus_connection_pop_message(self.0) };
        (!ptr.is_null()).then(|| Message(ptr))
    }
}

pub(super) fn check(result: i32) -> Result<(), String> {
    if result == 0 {
        Err(ALLOCATION_FAILED.into())
    } else {
        Ok(())
    }
}
pub struct Message(pub(super) Ptr);
impl Drop for Message {
    fn drop(&mut self) {
        unsafe {
            dbus_message_unref(self.0);
        }
    }
}
impl Message {
    pub fn new_call(dest: &CStr, path: &CStr, iface: &CStr, method: &CStr) -> Result<Self, String> {
        let msg = unsafe {
            dbus_message_new_method_call(
                dest.as_ptr(),
                path.as_ptr(),
                iface.as_ptr(),
                method.as_ptr(),
            )
        };
        if msg.is_null() {
            Err(ALLOCATION_FAILED.into())
        } else {
            Ok(Self(msg))
        }
    }
    pub(super) fn append(
        &mut self,
        fill: impl FnOnce(&mut RawIter) -> Result<(), String>,
    ) -> Result<(), String> {
        let mut root = RawIter::default();
        // SAFETY: the unique message borrow outlives all append operations.
        unsafe {
            dbus_message_iter_init_append(self.0, &mut root);
        }
        fill(&mut root)
    }
    pub fn signal_path(&self, iface: &CStr, member: &CStr) -> Option<&CStr> {
        // SAFETY: the path remains valid for the lifetime of the borrowed message.
        unsafe {
            if dbus_message_is_signal(self.0, iface.as_ptr(), member.as_ptr()) == 0 {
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
    pub(super) fn container(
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
        if let Err(e) = fill(&mut child) {
            // SAFETY: opening succeeded, and the message will be discarded.
            unsafe {
                dbus_message_iter_abandon_container(self, &mut child);
            }
            return Err(e);
        }
        check(unsafe { dbus_message_iter_close_container(self, &mut child) })
    }
    pub(super) fn property(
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
    pub(super) fn boolean(&mut self, value: bool) -> Result<(), String> {
        check(unsafe {
            dbus_message_iter_append_basic(
                self,
                b'b'.into(),
                (&i32::from(value) as *const i32).cast(),
            )
        })
    }
    pub(super) fn string(&mut self, s: &CStr) -> Result<(), String> {
        check(unsafe {
            dbus_message_iter_append_basic(self, b's'.into(), (&s.as_ptr() as *const Str).cast())
        })
    }
}

#[derive(Clone, Copy)]
pub struct Iter<'a>(pub(super) RawIter, PhantomData<&'a Message>);
impl<'a> Iter<'a> {
    pub(super) fn kind(&mut self) -> u8 {
        unsafe { dbus_message_iter_get_arg_type(&mut self.0) as u8 }
    }
    pub(super) fn array_of(mut self, element: u8) -> Option<Self> {
        let contents = self.child(b'a')?;
        // SAFETY: the iterator is on an array and its message is still alive.
        if unsafe { dbus_message_iter_get_element_type(&mut self.0) } != i32::from(element) {
            return None;
        }
        Some(contents)
    }
    pub fn next(mut self) -> Self {
        if self.kind() != 0 {
            unsafe {
                dbus_message_iter_next(&mut self.0);
            }
        }
        self
    }
    pub(super) fn child(mut self, kind: u8) -> Option<Self> {
        if self.kind() != kind {
            return None;
        }
        let mut out = RawIter::default();
        unsafe {
            dbus_message_iter_recurse(&mut self.0, &mut out);
        }
        Some(Self(out, PhantomData))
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
}
