use super::{
    BackendHost, GpSystemEvent, PadBackend, PadCode, PadEvent, PadId, PadOrderBackend, ReceiptTime,
    keyboard_owner, uuid_from_bytes,
};
use crate::backend::axis_fix::{AxisRange, DirectionState};
use crate::backend::poll_registration;
use crate::backend::unix_abi as sys;
use deadlib_platform::input::{KeyCode, RawKeyboardEvent};
use deadlib_log::{debug, info, warn};
use std::collections::HashMap;
use std::ffi::{CStr, c_char, c_void};
use std::fs;
use std::io::ErrorKind;
use std::mem::{MaybeUninit, size_of};
use std::os::unix::fs::OpenOptionsExt;
use std::os::unix::io::AsRawFd;
use std::sync::atomic::{AtomicU8, Ordering};

const POLLIN: i16 = 0x0001;
const POLLERR: i16 = 0x0008;
const POLLHUP: i16 = 0x0010;
const POLLNVAL: i16 = 0x0020;

const EV_KEY: u16 = 0x01;
const EV_ABS: u16 = 0x03;
const EV_SYN: u16 = 0x00;

const ABS_X: u16 = 0x00;
const ABS_Y: u16 = 0x01;
const ABS_RX: u16 = 0x03;
const ABS_RY: u16 = 0x04;
const ABS_HAT0X: u16 = 0x10;
const ABS_HAT0Y: u16 = 0x11;

const BTN_TRIGGER: u16 = 0x120;
const BTN_JOYSTICK_LAST: u16 = 0x12f;
const BTN_GAMEPAD: u16 = 0x130;
const BTN_GAMEPAD_LAST: u16 = 0x13f;
const BTN_SELECT: u16 = 0x13a;
const BTN_START: u16 = 0x13b;
const BTN_DPAD_UP: u16 = 0x220;
const BTN_DPAD_RIGHT: u16 = 0x223;
const BTN_TRIGGER_HAPPY1: u16 = 0x2c0;
const BTN_TRIGGER_HAPPY4: u16 = 0x2c3;

const KEY_CODE_END: u16 = 0x100; // BTN_MISC

const ENXIO: i32 = 6;
const ENODEV: i32 = 19;

const INPUT_PATH: &[u8] = b"/dev/input\0";
const INPUT_SUBSYSTEM: &[u8] = b"input\0";
const UDEV_NETLINK: &[u8] = b"udev\0";
const ID_INPUT_JOYSTICK: &[u8] = b"ID_INPUT_JOYSTICK\0";
const VALUE_ONE: &[u8] = b"1\0";
const ACTION_ADD: &[u8] = b"add\0";
const ACTION_REMOVE: &[u8] = b"remove\0";
const ID_INPUT_KEY: &[u8] = b"ID_INPUT_KEY\0";
const ID_INPUT_KEYBOARD: &[u8] = b"ID_INPUT_KEYBOARD\0";
const INOTIFY_MASK: u32 =
    sys::IN_CREATE | sys::IN_DELETE | sys::IN_ATTRIB | sys::IN_MOVED_TO | sys::IN_MOVED_FROM;
const IOC_NRBITS: u32 = 8;
const IOC_TYPEBITS: u32 = 8;
const IOC_SIZEBITS: u32 = 14;
const IOC_NRSHIFT: u32 = 0;
const IOC_TYPESHIFT: u32 = IOC_NRSHIFT + IOC_NRBITS;
const IOC_SIZESHIFT: u32 = IOC_TYPESHIFT + IOC_TYPEBITS;
const IOC_DIRSHIFT: u32 = IOC_SIZESHIFT + IOC_SIZEBITS;
const IOC_WRITE: u32 = 1;
const IOC_READ: u32 = 2;

type UdevCtxHandle = c_void;
type UdevEnumHandle = c_void;
type UdevListHandle = c_void;
type UdevDeviceHandle = c_void;
type UdevMonitorHandle = c_void;

#[repr(C)]
#[derive(Clone, Copy)]
struct PollFd {
    fd: i32,
    events: i16,
    revents: i16,
}

// The kernel's `struct input_event` embeds a `struct timeval` whose fields are
// plain `long`, so their width tracks the userspace ABI's pointer width (4
// bytes on i686, 8 bytes on x86_64/aarch64) rather than being fixed at 64
// bits. Mismatching this silently misaligns every field after the first
// event in a read buffer.
#[cfg(target_pointer_width = "64")]
type EvTime = i64;
#[cfg(target_pointer_width = "32")]
type EvTime = i32;

#[repr(C)]
#[derive(Clone, Copy)]
struct InputEventRaw {
    tv_sec: EvTime,
    tv_usec: EvTime,
    type_: u16,
    code: u16,
    value: i32,
}

#[repr(C)]
struct InputAbsInfo {
    value: i32,
    minimum: i32,
    maximum: i32,
    fuzz: i32,
    flat: i32,
    resolution: i32,
}

// The kernel writes fixed-size records, so a width mismatch here desynchronises
// the whole read buffer rather than failing loudly. Pin the layout at compile
// time: 16 bytes on 32-bit ABIs, 24 on 64-bit.
#[cfg(target_pointer_width = "64")]
const _: () = assert!(std::mem::size_of::<InputEventRaw>() == 24);
#[cfg(target_pointer_width = "32")]
const _: () = assert!(std::mem::size_of::<InputEventRaw>() == 16);

#[link(name = "udev")]
// SAFETY: These are direct libudev FFI declarations. Callers must pass live libudev handles,
// valid NUL-terminated strings, and only dereference returned pointers according to libudev's
// ownership/lifetime rules.
unsafe extern "C" {
    fn udev_new() -> *mut UdevCtxHandle;
    fn udev_unref(udev: *mut UdevCtxHandle) -> *mut UdevCtxHandle;

    fn udev_enumerate_new(udev: *mut UdevCtxHandle) -> *mut UdevEnumHandle;
    fn udev_enumerate_unref(enumerate: *mut UdevEnumHandle) -> *mut UdevEnumHandle;
    fn udev_enumerate_add_match_subsystem(
        enumerate: *mut UdevEnumHandle,
        subsystem: *const c_char,
    ) -> i32;
    fn udev_enumerate_scan_devices(enumerate: *mut UdevEnumHandle) -> i32;
    fn udev_enumerate_get_list_entry(enumerate: *mut UdevEnumHandle) -> *mut UdevListHandle;

    fn udev_list_entry_get_next(list_entry: *mut UdevListHandle) -> *mut UdevListHandle;
    fn udev_list_entry_get_name(list_entry: *mut UdevListHandle) -> *const c_char;

    fn udev_device_new_from_syspath(
        udev: *mut UdevCtxHandle,
        syspath: *const c_char,
    ) -> *mut UdevDeviceHandle;
    fn udev_device_unref(device: *mut UdevDeviceHandle) -> *mut UdevDeviceHandle;
    fn udev_device_get_devnode(device: *mut UdevDeviceHandle) -> *const c_char;
    fn udev_device_get_action(device: *mut UdevDeviceHandle) -> *const c_char;
    fn udev_device_get_property_value(
        device: *mut UdevDeviceHandle,
        key: *const c_char,
    ) -> *const c_char;

    fn udev_monitor_new_from_netlink(
        udev: *mut UdevCtxHandle,
        name: *const c_char,
    ) -> *mut UdevMonitorHandle;
    fn udev_monitor_unref(monitor: *mut UdevMonitorHandle) -> *mut UdevMonitorHandle;
    fn udev_monitor_filter_add_match_subsystem_devtype(
        monitor: *mut UdevMonitorHandle,
        subsystem: *const c_char,
        devtype: *const c_char,
    ) -> i32;
    fn udev_monitor_enable_receiving(monitor: *mut UdevMonitorHandle) -> i32;
    fn udev_monitor_get_fd(monitor: *mut UdevMonitorHandle) -> i32;
    fn udev_monitor_receive_device(monitor: *mut UdevMonitorHandle) -> *mut UdevDeviceHandle;

    fn poll(fds: *mut PollFd, nfds: usize, timeout: i32) -> i32;
    fn read(fd: i32, buf: *mut c_void, count: usize) -> isize;
}

struct Dev {
    id: PadId,
    uuid: [u8; 16],
    name: String,
    path: String,
    file: std::fs::File,
    directions: DirectionState,
    axis_ranges: [Option<AxisRange>; 2],
}

struct KeyDev {
    path: String,
    file: std::fs::File,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum DevClass {
    Pad,
    Keyboard,
}

#[derive(Clone)]
struct DevSpec {
    class: DevClass,
    path: String,
    name: String,
    uuid: [u8; 16],
    vendor_id: Option<u16>,
    product_id: Option<u16>,
}

#[derive(Default)]
struct FallbackScratch {
    dev_seen: Vec<bool>,
    key_seen: Vec<bool>,
    specs: Vec<DevSpec>,
}

#[derive(Default)]
struct CapabilityBits(Vec<u64>);

struct InotifyWatch {
    fd: i32,
    wd: i32,
}

struct UdevContext(*mut UdevCtxHandle);
struct UdevEnumerate(*mut UdevEnumHandle);
struct UdevDevice(*mut UdevDeviceHandle);
struct UdevMonitor(*mut UdevMonitorHandle);

struct UdevState {
    _ctx: UdevContext,
    monitor: UdevMonitor,
}

const fn iow(type_: u8, nr: u8, size: usize) -> sys::Request {
    ((IOC_WRITE << IOC_DIRSHIFT)
        | ((type_ as u32) << IOC_TYPESHIFT)
        | ((nr as u32) << IOC_NRSHIFT)
        | ((size as u32) << IOC_SIZESHIFT)) as sys::Request
}

const EVIOCSCLOCKID: sys::Request = iow(b'E', 0xa0, size_of::<std::ffi::c_int>());

const fn eviocgabs(axis: u16) -> sys::Request {
    ((IOC_READ << IOC_DIRSHIFT)
        | ((b'E' as u32) << IOC_TYPESHIFT)
        | ((0x40 + axis as u32) << IOC_NRSHIFT)
        | ((size_of::<InputAbsInfo>() as u32) << IOC_SIZESHIFT)) as sys::Request
}

fn axis_range(file: &std::fs::File, axis: u16) -> Option<AxisRange> {
    let mut info = MaybeUninit::<InputAbsInfo>::uninit();
    // SAFETY: EVIOCGABS writes one input_absinfo into the correctly sized output
    // buffer. A failed ioctl leaves it unread and disables this axis workaround.
    if unsafe { sys::ioctl(file.as_raw_fd(), eviocgabs(axis), info.as_mut_ptr()) } < 0 {
        return None;
    }
    // SAFETY: The successful EVIOCGABS initialized the complete output struct.
    let info = unsafe { info.assume_init() };
    AxisRange::new(info.minimum, info.maximum)
}

fn emit_abs_event(
    dev: &mut Dev,
    code: u16,
    value: i32,
    timestamp: std::time::Instant,
    host_nanos: u64,
    emit_pad: &mut impl FnMut(PadEvent),
) {
    emit_pad(PadEvent::RawAxis {
        id: dev.id,
        timestamp,
        host_nanos,
        code: PadCode(code_u32(EV_ABS, code)),
        uuid: dev.uuid,
        value: value as f32,
    });

    match code {
        ABS_HAT0X | ABS_HAT0Y => dev.directions.set_hat(code == ABS_HAT0X, value),
        ABS_X | ABS_Y => {
            let Some(range) = dev.axis_ranges[usize::from(code)] else {
                return;
            };
            dev.directions
                .set_axis(code == ABS_X, range.directions(value));
        }
        _ => return,
    }
    dev.directions.emit(emit_pad, dev.id, timestamp, host_nanos);
}

fn disconnect_dev(
    mut dev: Dev,
    emit_pad: &mut impl FnMut(PadEvent),
    emit_sys: &mut impl FnMut(GpSystemEvent),
    host: BackendHost,
) {
    if dev.directions.is_pressed() {
        let (timestamp, host_nanos) = host.sample_time();
        dev.directions
            .release(emit_pad, dev.id, timestamp, host_nanos);
    }
    emit_sys(GpSystemEvent::Disconnected {
        name: dev.name,
        id: dev.id,
        backend: PadBackend::LinuxEvdev,
        initial: false,
    });
}

enum Discovery {
    Udev(UdevState),
    Inotify(InotifyWatch),
    None,
}

enum HotplugEvent {
    Add(DevSpec),
    Remove(String),
}

const CAPTURE_ENABLED: u8 = 1 << 0;
const WINDOW_FOCUSED: u8 = 1 << 1;
const CAPTURE_ACTIVE: u8 = CAPTURE_ENABLED | WINDOW_FOCUSED;
static KEYBOARD_CAPTURE_STATE: AtomicU8 = AtomicU8::new(CAPTURE_ENABLED);

#[derive(Default)]
struct KeyboardStartupStats {
    opened: u32,
    unreadable: u32,
    permission_denied: u32,
}

#[inline(always)]
pub fn set_keyboard_window_focused(focused: bool) {
    set_keyboard_capture_flag(WINDOW_FOCUSED, focused);
}

#[inline(always)]
pub fn set_keyboard_capture_enabled(enabled: bool) {
    set_keyboard_capture_flag(CAPTURE_ENABLED, enabled);
}

#[inline(always)]
fn keyboard_backend_active() -> bool {
    keyboard_owner().evdev
}

#[inline(always)]
fn keyboard_edge_captured(pressed: bool) -> bool {
    edge_captured(KEYBOARD_CAPTURE_STATE.load(Ordering::Relaxed), pressed)
}

// Releases only need focus, so keys let go during transitions don't stick.
#[inline(always)]
const fn edge_captured(state: u8, pressed: bool) -> bool {
    if pressed {
        state == CAPTURE_ACTIVE
    } else {
        state & WINDOW_FOCUSED != 0
    }
}

#[inline(always)]
fn set_keyboard_capture_flag(flag: u8, enabled: bool) {
    if enabled {
        KEYBOARD_CAPTURE_STATE.fetch_or(flag, Ordering::Relaxed);
    } else {
        KEYBOARD_CAPTURE_STATE.fetch_and(!flag, Ordering::Relaxed);
    }
}

#[inline(always)]
fn publish_keyboard_backend_state(key_devs: &[KeyDev], unreadable: &[String]) {
    super::publish_keyboard_owner(!key_devs.is_empty() && unreadable.is_empty());
}

fn log_keyboard_startup(stats: &KeyboardStartupStats) {
    if stats.unreadable != 0 {
        warn!(
            "linux evdev could not open {} keyboard(s) ({} due to permissions); using window keyboard events",
            stats.unreadable, stats.permission_denied
        );
    } else if stats.opened != 0 {
        info!(
            "linux evdev reading {} keyboard(s) with kernel timestamps",
            stats.opened
        );
    } else {
        info!("linux evdev found no keyboards; using window keyboard events");
    }
}

impl CapabilityBits {
    fn parse(text: &str) -> Self {
        let mut words = Vec::new();
        for chunk in text.split_whitespace().rev() {
            let Ok(word) = u64::from_str_radix(chunk, 16) else {
                return Self::default();
            };
            words.push(word);
        }
        Self(words)
    }

    #[inline(always)]
    fn has(&self, bit: u16) -> bool {
        let word = (bit as usize) >> 6;
        word < self.0.len() && ((self.0[word] >> (bit as usize & 63)) & 1) != 0
    }

    fn has_range(&self, start: u16, end: u16) -> bool {
        let mut bit = start;
        while bit <= end {
            if self.has(bit) {
                return true;
            }
            bit = bit.saturating_add(1);
        }
        false
    }
}

impl InotifyWatch {
    fn new() -> Option<Self> {
        // SAFETY: `inotify_init1` takes only flag bits and returns a new owned fd
        // or a negative errno result.
        let fd = unsafe { sys::inotify_init1(sys::IN_NONBLOCK | sys::IN_CLOEXEC) };
        if fd < 0 {
            warn!(
                "linux evdev could not create inotify fallback for /dev/input: {}",
                std::io::Error::last_os_error()
            );
            return None;
        }
        // SAFETY: `fd` is a live inotify descriptor owned by this constructor, and
        // `INPUT_PATH` is a static NUL-terminated byte string.
        let wd = unsafe { sys::inotify_add_watch(fd, INPUT_PATH.as_ptr().cast(), INOTIFY_MASK) };
        if wd < 0 {
            warn!(
                "linux evdev could not watch /dev/input for hotplug fallback: {}",
                std::io::Error::last_os_error()
            );
            // SAFETY: `fd` is still uniquely owned on this error path and must be
            // closed before returning.
            unsafe {
                sys::close(fd);
            }
            return None;
        }
        Some(Self { fd, wd })
    }

    #[inline(always)]
    const fn pollfd(&self) -> PollFd {
        PollFd {
            fd: self.fd,
            events: POLLIN,
            revents: 0,
        }
    }

    fn drain(&self) {
        let mut buf = [0u8; 1024];
        loop {
            // SAFETY: `self.fd` is the live inotify descriptor owned by this
            // watcher, and `buf` is writable stack storage for the read call.
            let n = unsafe { read(self.fd, buf.as_mut_ptr().cast(), buf.len()) };
            if n > 0 {
                continue;
            }
            if n == 0 {
                return;
            }
            let err = std::io::Error::last_os_error();
            if err.raw_os_error() == Some(sys::EAGAIN) {
                return;
            }
            warn!("linux evdev inotify fallback read failed: {err}");
            return;
        }
    }
}

impl Drop for InotifyWatch {
    fn drop(&mut self) {
        // SAFETY: `wd` belongs to `fd`, and both are owned by this watcher. We
        // remove the watch and close the descriptor exactly once on drop.
        unsafe {
            sys::inotify_rm_watch(self.fd, self.wd);
            sys::close(self.fd);
        }
    }
}

impl UdevContext {
    fn new() -> Option<Self> {
        // SAFETY: `udev_new` returns either a new owned context pointer or null.
        let ptr = unsafe { udev_new() };
        (!ptr.is_null()).then_some(Self(ptr))
    }

    fn enumerate(&self) -> Option<UdevEnumerate> {
        // SAFETY: `self.0` is a live udev context owned by this wrapper.
        let ptr = unsafe { udev_enumerate_new(self.0) };
        (!ptr.is_null()).then_some(UdevEnumerate(ptr))
    }

    fn device_from_syspath(&self, syspath: &CStr) -> Option<UdevDevice> {
        // SAFETY: `self.0` is a live udev context and `syspath` is a valid
        // NUL-terminated C string that lives for the duration of the call.
        let ptr = unsafe { udev_device_new_from_syspath(self.0, syspath.as_ptr()) };
        (!ptr.is_null()).then_some(UdevDevice(ptr))
    }

    fn monitor(&self) -> Option<UdevMonitor> {
        // SAFETY: `self.0` is a live udev context and `UDEV_NETLINK` is a static
        // NUL-terminated string.
        let ptr = unsafe { udev_monitor_new_from_netlink(self.0, UDEV_NETLINK.as_ptr().cast()) };
        if ptr.is_null() {
            return None;
        }
        // SAFETY: `ptr` is the live monitor handle returned above, and the
        // subsystem string is a static NUL-terminated byte string.
        if unsafe {
            udev_monitor_filter_add_match_subsystem_devtype(
                ptr,
                INPUT_SUBSYSTEM.as_ptr().cast(),
                std::ptr::null(),
            )
        } != 0
        {
            // SAFETY: `ptr` is still uniquely owned on this error path and must be
            // unref'd before returning.
            unsafe {
                udev_monitor_unref(ptr);
            }
            return None;
        }
        // SAFETY: `ptr` remains a live monitor handle owned by this constructor.
        if unsafe { udev_monitor_enable_receiving(ptr) } != 0 {
            // SAFETY: `ptr` is still uniquely owned on this error path and must be
            // unref'd before returning.
            unsafe {
                udev_monitor_unref(ptr);
            }
            return None;
        }
        Some(UdevMonitor(ptr))
    }
}

impl Drop for UdevContext {
    fn drop(&mut self) {
        // SAFETY: this wrapper owns the udev context pointer and releases it once
        // here on drop.
        unsafe {
            udev_unref(self.0);
        }
    }
}

impl UdevEnumerate {
    fn configure_for_input_subsystem(&self) -> bool {
        // SAFETY: `self.0` is a live enumerate handle and all string pointers are
        // static NUL-terminated byte strings.
        unsafe {
            udev_enumerate_add_match_subsystem(self.0, INPUT_SUBSYSTEM.as_ptr().cast()) == 0
                && udev_enumerate_scan_devices(self.0) == 0
        }
    }

    fn syspaths(&self) -> Vec<String> {
        let mut out = Vec::new();
        // SAFETY: `self.0` is a live enumerate handle, and libudev returns a linked
        // list whose nodes remain valid while the enumerate object is alive.
        let mut entry = unsafe { udev_enumerate_get_list_entry(self.0) };
        while !entry.is_null() {
            // SAFETY: `entry` is a live node from the enumerate list.
            let name = unsafe { udev_list_entry_get_name(entry) };
            if !name.is_null() {
                out.push(
                    // SAFETY: `name` was checked for null above and points to a
                    // valid NUL-terminated string owned by libudev.
                    unsafe { CStr::from_ptr(name) }
                        .to_string_lossy()
                        .into_owned(),
                );
            }
            // SAFETY: `entry` is a live node from the enumerate list.
            entry = unsafe { udev_list_entry_get_next(entry) };
        }
        out
    }
}

impl Drop for UdevEnumerate {
    fn drop(&mut self) {
        // SAFETY: this wrapper owns the enumerate pointer and releases it once
        // here on drop.
        unsafe {
            udev_enumerate_unref(self.0);
        }
    }
}

impl UdevDevice {
    fn devnode(&self) -> Option<String> {
        // SAFETY: `self.0` is a live udev device handle and the returned pointer,
        // if non-null, remains valid while the handle is alive.
        ptr_to_string(unsafe { udev_device_get_devnode(self.0) })
    }

    fn action_matches(&self, value: &[u8]) -> bool {
        // SAFETY: `self.0` is a live udev device handle and the returned pointer,
        // if non-null, remains valid while the handle is alive.
        cstr_matches(unsafe { udev_device_get_action(self.0) }, value)
    }

    // Split and NKRO interfaces are often only ID_INPUT_KEY. A joystick with
    // keys is both, as window events get those keys too.
    fn classes(&self, path: &str) -> [Option<DevClass>; 2] {
        let pad = self.property_matches(ID_INPUT_JOYSTICK, VALUE_ONE);
        let keys = (self.property_matches(ID_INPUT_KEYBOARD, VALUE_ONE)
            || self.property_matches(ID_INPUT_KEY, VALUE_ONE))
            && node_sends_mapped_keys(path);
        [
            pad.then_some(DevClass::Pad),
            keys.then_some(DevClass::Keyboard),
        ]
    }

    fn for_each_spec(&self, push: impl FnMut(DevSpec)) {
        if let Some(path) = self.devnode() {
            for_each_spec(&path, self.classes(&path), push);
        }
    }

    fn property_matches(&self, key: &[u8], value: &[u8]) -> bool {
        cstr_matches(
            // SAFETY: `self.0` is a live udev device handle, `key` is a valid
            // NUL-terminated byte string, and the returned pointer, if non-null,
            // remains valid while the handle is alive.
            unsafe { udev_device_get_property_value(self.0, key.as_ptr().cast()) },
            value,
        )
    }
}

impl Drop for UdevDevice {
    fn drop(&mut self) {
        // SAFETY: this wrapper owns the device pointer and releases it once here
        // on drop.
        unsafe {
            udev_device_unref(self.0);
        }
    }
}

impl UdevMonitor {
    #[inline(always)]
    fn pollfd(&self) -> PollFd {
        PollFd {
            // SAFETY: `self.0` is a live monitor handle and libudev returns the
            // underlying pollable fd by value.
            fd: unsafe { udev_monitor_get_fd(self.0) },
            events: POLLIN,
            revents: 0,
        }
    }

    fn collect_hotplug(&self, out: &mut Vec<HotplugEvent>) {
        loop {
            // SAFETY: `self.0` is a live monitor handle; libudev returns either a
            // newly owned device pointer or null when no event is pending.
            let ptr = unsafe { udev_monitor_receive_device(self.0) };
            if ptr.is_null() {
                break;
            }
            let dev = UdevDevice(ptr);
            if dev.action_matches(ACTION_ADD) {
                dev.for_each_spec(|spec| out.push(HotplugEvent::Add(spec)));
                continue;
            }
            if dev.action_matches(ACTION_REMOVE)
                && let Some(path) = dev.devnode()
            {
                out.push(HotplugEvent::Remove(path));
            }
        }
    }
}

impl Drop for UdevMonitor {
    fn drop(&mut self) {
        // SAFETY: this wrapper owns the monitor pointer and releases it once here
        // on drop.
        unsafe {
            udev_monitor_unref(self.0);
        }
    }
}

impl UdevState {
    fn new() -> Option<Self> {
        let ctx = UdevContext::new()?;
        let monitor = ctx.monitor()?;
        Some(Self { _ctx: ctx, monitor })
    }

    fn enumerate_specs(&self) -> Vec<DevSpec> {
        let Some(enumerate) = self._ctx.enumerate() else {
            return Vec::new();
        };
        if !enumerate.configure_for_input_subsystem() {
            return Vec::new();
        }
        let mut out = Vec::new();
        for syspath in enumerate.syspaths() {
            let Ok(syspath) = std::ffi::CString::new(syspath) else {
                continue;
            };
            let Some(dev) = self._ctx.device_from_syspath(syspath.as_c_str()) else {
                continue;
            };
            dev.for_each_spec(|spec| out.push(spec));
        }
        out.sort_unstable_by(|a, b| (&a.path, a.class).cmp(&(&b.path, b.class)));
        out.dedup_by(|a, b| a.path == b.path && a.class == b.class);
        out
    }
}

#[inline(always)]
fn ptr_to_string(ptr: *const c_char) -> Option<String> {
    (!ptr.is_null()).then(|| {
        // SAFETY: callers only pass pointers returned by libudev, and the pointer
        // was checked for null above before converting it to `CStr`.
        unsafe { CStr::from_ptr(ptr) }
            .to_string_lossy()
            .into_owned()
    })
}

#[inline(always)]
fn cstr_matches(ptr: *const c_char, expected: &[u8]) -> bool {
    // SAFETY: callers only pass pointers returned by libudev. The pointer is
    // checked for null before converting it to `CStr`.
    !ptr.is_null() && unsafe { CStr::from_ptr(ptr) }.to_bytes() == &expected[..expected.len() - 1]
}

#[inline(always)]
fn configure_evdev_clock(file: &std::fs::File) {
    let mut clock_id = deadlib_platform::host_time::CLOCK_ID;
    // SAFETY: `file` is a live evdev descriptor, `EVIOCSCLOCKID` expects a
    // writable `int*`, and `CLOCK_MONOTONIC` is valid on Linux.
    let rc = unsafe { sys::ioctl(file.as_raw_fd(), EVIOCSCLOCKID, &mut clock_id) };
    if rc < 0 {
        debug!(
            "linux evdev could not switch '{}' to CLOCK_MONOTONIC timestamps",
            file.as_raw_fd()
        );
    }
}

#[inline(always)]
fn code_u32(type_: u16, code: u16) -> u32 {
    ((type_ as u32) << 16) | code as u32
}

#[inline(always)]
fn read_trimmed(path: &str) -> Option<String> {
    let text = fs::read_to_string(path).ok()?;
    let text = text.trim_matches(|ch: char| ch.is_ascii_whitespace() || ch == '\0');
    (!text.is_empty()).then(|| text.to_string())
}

#[inline(always)]
fn read_hex_u16(path: &str) -> Option<u16> {
    let text = read_trimmed(path)?;
    u16::from_str_radix(text.trim_start_matches("0x"), 16).ok()
}

#[inline(always)]
fn event_name_from_path(path: &str) -> Option<&str> {
    let name = path.rsplit('/').next()?;
    (name.starts_with("event")
        && name.len() > 5
        && name[5..].bytes().all(|byte| byte.is_ascii_digit()))
    .then_some(name)
}

fn uuid_key_from_parts(
    uniq: Option<&str>,
    phys: Option<&str>,
    name: &str,
    vendor_id: Option<u16>,
    product_id: Option<u16>,
    path: &str,
) -> String {
    if let Some(uniq) = uniq {
        return format!("linux-evdev:uniq:{uniq}");
    }
    if let Some(phys) = phys {
        return format!("linux-evdev:phys:{phys}");
    }
    if !name.is_empty() || vendor_id.is_some() || product_id.is_some() {
        return format!(
            "linux-evdev:name:{name}|vid:{:04x}|pid:{:04x}",
            vendor_id.unwrap_or(0),
            product_id.unwrap_or(0),
        );
    }
    format!("linux-evdev:path:{path}")
}

#[inline(always)]
fn uuid_from_sys_device(
    sys: &str,
    name: &str,
    vendor_id: Option<u16>,
    product_id: Option<u16>,
    path: &str,
) -> [u8; 16] {
    let uniq = read_trimmed(&format!("{sys}/uniq"));
    let phys = read_trimmed(&format!("{sys}/phys"));
    let key = uuid_key_from_parts(
        uniq.as_deref(),
        phys.as_deref(),
        name,
        vendor_id,
        product_id,
        path,
    );
    uuid_from_bytes(key.as_bytes())
}

fn dev_spec_from_event_path(path: &str, class: DevClass) -> Option<DevSpec> {
    let event_name = event_name_from_path(path)?;
    let sys = format!("/sys/class/input/{event_name}/device");
    let name = read_trimmed(&format!("{sys}/name")).unwrap_or_else(|| format!("evdev:{path}"));
    let vendor_id = read_hex_u16(&format!("{sys}/id/vendor"));
    let product_id = read_hex_u16(&format!("{sys}/id/product"));
    Some(DevSpec {
        class,
        path: path.to_string(),
        uuid: uuid_from_sys_device(&sys, &name, vendor_id, product_id, path),
        name,
        vendor_id,
        product_id,
    })
}

fn for_each_spec(path: &str, classes: [Option<DevClass>; 2], mut push: impl FnMut(DevSpec)) {
    let mut classes = classes.into_iter().flatten();
    let Some(first) = classes.next() else {
        return;
    };
    let Some(spec) = dev_spec_from_event_path(path, first) else {
        return;
    };
    for class in classes {
        push(DevSpec {
            class,
            ..spec.clone()
        });
    }
    push(spec);
}

#[inline(always)]
fn looks_like_controller(ev: &CapabilityBits, key: &CapabilityBits, abs: &CapabilityBits) -> bool {
    if !ev.has(EV_KEY) {
        return false;
    }
    let face = key.has_range(BTN_GAMEPAD, BTN_GAMEPAD_LAST);
    let joystick = key.has_range(BTN_TRIGGER, BTN_JOYSTICK_LAST);
    let dpad = key.has_range(BTN_DPAD_UP, BTN_DPAD_RIGHT)
        || key.has_range(BTN_TRIGGER_HAPPY1, BTN_TRIGGER_HAPPY4);
    let menu = key.has(BTN_START) || key.has(BTN_SELECT);
    let sticks = abs.has(ABS_X) || abs.has(ABS_Y) || abs.has(ABS_RX) || abs.has(ABS_RY);
    let hats = abs.has(ABS_HAT0X) || abs.has(ABS_HAT0Y);
    let primaries = face || joystick || dpad || hats;
    primaries && (dpad || menu || sticks || hats)
}

fn sends_mapped_keys(ev: &CapabilityBits, key: &CapabilityBits) -> bool {
    ev.has(EV_KEY)
        && (1..KEY_CODE_END).any(|code| key.has(code) && KeyCode::from_evdev_code(code).is_some())
}

fn read_capabilities(sys: &str, kind: &str) -> CapabilityBits {
    read_trimmed(&format!("{sys}/capabilities/{kind}"))
        .map_or_else(CapabilityBits::default, |text| CapabilityBits::parse(&text))
}

fn node_sends_mapped_keys(path: &str) -> bool {
    event_name_from_path(path).is_some_and(|event_name| {
        let sys = format!("/sys/class/input/{event_name}/device");
        sends_mapped_keys(
            &read_capabilities(&sys, "ev"),
            &read_capabilities(&sys, "key"),
        )
    })
}

fn fallback_classes(path: &str) -> [Option<DevClass>; 2] {
    let Some(event_name) = event_name_from_path(path) else {
        return [None; 2];
    };
    let sys = format!("/sys/class/input/{event_name}/device");
    let ev = read_capabilities(&sys, "ev");
    let key = read_capabilities(&sys, "key");
    let abs = read_capabilities(&sys, "abs");
    [
        looks_like_controller(&ev, &key, &abs).then_some(DevClass::Pad),
        sends_mapped_keys(&ev, &key).then_some(DevClass::Keyboard),
    ]
}

#[inline(always)]
fn clear_seen(seen: &mut Vec<bool>, len: usize) {
    seen.resize(len, false);
    seen.fill(false);
}

fn scan_fallback(scratch: &mut FallbackScratch, devs: &[Dev], key_devs: &[KeyDev]) {
    clear_seen(&mut scratch.dev_seen, devs.len());
    clear_seen(&mut scratch.key_seen, key_devs.len());
    scratch.specs.clear();

    if let Ok(entries) = fs::read_dir("/dev/input") {
        for entry in entries.flatten() {
            let name = entry.file_name();
            if !name.to_string_lossy().starts_with("event") {
                continue;
            }
            let path_buf = entry.path();
            let path = path_buf.to_string_lossy();
            let pad_idx = devs.iter().position(|dev| dev.path == path.as_ref());
            let key_idx = key_devs.iter().position(|dev| dev.path == path.as_ref());
            if let Some(idx) = pad_idx {
                scratch.dev_seen[idx] = true;
            }
            if let Some(idx) = key_idx {
                scratch.key_seen[idx] = true;
            }
            if pad_idx.is_some() && key_idx.is_some() {
                continue;
            }
            // A node can be both, so open whichever side is missing.
            let [pad, key] = fallback_classes(path.as_ref());
            let missing = [
                pad.filter(|_| pad_idx.is_none()),
                key.filter(|_| key_idx.is_none()),
            ];
            for_each_spec(path.as_ref(), missing, |spec| scratch.specs.push(spec));
        }
    }
    scratch
        .specs
        .sort_unstable_by(|a, b| (&a.path, a.class).cmp(&(&b.path, b.class)));
}

fn remove_dev_by_path(
    path: &str,
    devs: &mut Vec<Dev>,
    key_devs: &mut Vec<KeyDev>,
    unreadable: &mut Vec<String>,
    emit_pad: &mut impl FnMut(PadEvent),
    emit_sys: &mut impl FnMut(GpSystemEvent),
    host: BackendHost,
) {
    // A node can be both a pad and a keyboard.
    if let Some(idx) = devs.iter().position(|dev| dev.path == path) {
        let dev = devs.swap_remove(idx);
        disconnect_dev(dev, emit_pad, emit_sys, host);
    }
    let unreadable_len = unreadable.len();
    unreadable.retain(|node| node != path);
    let key_idx = key_devs.iter().position(|dev| dev.path == path);
    if let Some(idx) = key_idx {
        key_devs.swap_remove(idx);
    }
    if key_idx.is_some() || unreadable.len() != unreadable_len {
        publish_keyboard_backend_state(key_devs, unreadable);
    }
}

enum ReadBatch {
    Bytes(usize),
    WouldBlock,
    ClosedOrError,
}

fn open_evdev_nonblocking(path: &str) -> std::io::Result<std::fs::File> {
    fs::OpenOptions::new()
        .read(true)
        .custom_flags(sys::O_NONBLOCK)
        .open(path)
}

fn read_evdev_batch(fd: i32, buf: &mut [u8]) -> ReadBatch {
    loop {
        // SAFETY: `buf` is valid writable storage for `InputEventRaw` values
        // and `fd` is an open non-blocking evdev file descriptor.
        let n = unsafe { read(fd, buf.as_mut_ptr().cast(), buf.len()) };
        if n > 0 {
            return ReadBatch::Bytes(n as usize);
        }
        if n == 0 {
            return ReadBatch::ClosedOrError;
        }
        match std::io::Error::last_os_error().raw_os_error() {
            Some(sys::EINTR) => continue,
            Some(sys::EAGAIN) => return ReadBatch::WouldBlock,
            _ => return ReadBatch::ClosedOrError,
        }
    }
}

fn open_dev(
    spec: DevSpec,
    id: PadId,
    initial: bool,
    axis_fix: bool,
    emit_sys: &mut impl FnMut(GpSystemEvent),
) -> Option<Dev> {
    let file = match open_evdev_nonblocking(&spec.path) {
        Ok(file) => file,
        Err(err) => {
            warn!(
                "linux evdev could not open controller candidate '{}' at '{}': {err}",
                spec.name, spec.path
            );
            return None;
        }
    };
    configure_evdev_clock(&file);
    let axis_ranges = if axis_fix {
        [axis_range(&file, ABS_X), axis_range(&file, ABS_Y)]
    } else {
        [None; 2]
    };
    emit_sys(GpSystemEvent::Connected {
        name: spec.name.clone(),
        id,
        vendor_id: spec.vendor_id,
        product_id: spec.product_id,
        backend: PadBackend::LinuxEvdev,
        initial,
    });
    Some(Dev {
        id,
        uuid: spec.uuid,
        name: spec.name,
        path: spec.path,
        file,
        directions: DirectionState::default(),
        axis_ranges,
    })
}

#[inline(always)]
fn node_vanished(err: &std::io::Error) -> bool {
    err.kind() == ErrorKind::NotFound || matches!(err.raw_os_error(), Some(ENODEV | ENXIO))
}

fn open_key_dev(
    spec: DevSpec,
    unreadable: &mut Vec<String>,
    stats: Option<&mut KeyboardStartupStats>,
) -> Option<KeyDev> {
    let file = match open_evdev_nonblocking(&spec.path) {
        Ok(file) => file,
        Err(err) if node_vanished(&err) => {
            debug!(
                "linux evdev keyboard candidate '{}' at '{}' vanished: {err}",
                spec.name, spec.path
            );
            return None;
        }
        Err(err) => {
            if let Some(stats) = stats {
                stats.unreadable = stats.unreadable.saturating_add(1);
                if err.kind() == ErrorKind::PermissionDenied {
                    stats.permission_denied = stats.permission_denied.saturating_add(1);
                }
            }
            warn!(
                "linux evdev could not open keyboard '{}' at '{}': {err}; using window keyboard events",
                spec.name, spec.path
            );
            if !unreadable.contains(&spec.path) {
                unreadable.push(spec.path);
            }
            return None;
        }
    };
    if let Some(stats) = stats {
        stats.opened = stats.opened.saturating_add(1);
    }
    unreadable.retain(|node| *node != spec.path);
    configure_evdev_clock(&file);
    Some(KeyDev {
        path: spec.path,
        file,
    })
}

fn add_dev_if_new(
    spec: DevSpec,
    devs: &mut Vec<Dev>,
    id_by_uuid: &mut HashMap<[u8; 16], PadId>,
    initial: bool,
    emit_sys: &mut impl FnMut(GpSystemEvent),
    host: BackendHost,
) {
    if devs.iter().any(|dev| dev.path == spec.path) {
        return;
    }
    if host.device_claimed(spec.vendor_id, spec.product_id) {
        deadlib_log::debug!(
            "linux evdev: ignoring pad (vid={:04x?} pid={:04x?}); claimed by another input provider",
            spec.vendor_id,
            spec.product_id
        );
        return;
    }
    let existing_id = id_by_uuid.get(&spec.uuid).copied();
    // Stable, persisted slot so this pad keeps the same PadId across launches.
    let id =
        existing_id.unwrap_or_else(|| host.pad_id_for_uuid(PadOrderBackend::LinuxEvdev, spec.uuid));
    if let Some(dev) = open_dev(spec, id, initial, host.axis_fix(), emit_sys) {
        if existing_id.is_none() {
            id_by_uuid.insert(dev.uuid, id);
        }
        devs.push(dev);
    }
}

// Callers publish once the whole batch is open.
fn add_key_dev_if_new(
    spec: DevSpec,
    key_devs: &mut Vec<KeyDev>,
    unreadable: &mut Vec<String>,
    stats: Option<&mut KeyboardStartupStats>,
) {
    if key_devs.iter().any(|dev| dev.path == spec.path) {
        return;
    }
    if let Some(dev) = open_key_dev(spec, unreadable, stats) {
        key_devs.push(dev);
    }
}

fn refresh_fallback(
    devs: &mut Vec<Dev>,
    key_devs: &mut Vec<KeyDev>,
    unreadable: &mut Vec<String>,
    id_by_uuid: &mut HashMap<[u8; 16], PadId>,
    scratch: &mut FallbackScratch,
    scan_keyboards: bool,
    emit_pad: &mut impl FnMut(PadEvent),
    emit_sys: &mut impl FnMut(GpSystemEvent),
    host: BackendHost,
) {
    scan_fallback(scratch, devs, key_devs);

    for idx in (0..devs.len()).rev() {
        if scratch.dev_seen[idx] {
            continue;
        }
        let dev = devs.swap_remove(idx);
        disconnect_dev(dev, emit_pad, emit_sys, host);
    }
    for idx in (0..key_devs.len()).rev() {
        if scratch.key_seen[idx] {
            continue;
        }
        key_devs.swap_remove(idx);
    }

    // Retried below, so nodes that became readable open now.
    unreadable.clear();
    for spec in scratch.specs.drain(..) {
        match spec.class {
            DevClass::Pad => add_dev_if_new(spec, devs, id_by_uuid, false, emit_sys, host),
            DevClass::Keyboard if scan_keyboards => {
                add_key_dev_if_new(spec, key_devs, unreadable, None)
            }
            DevClass::Keyboard => {}
        }
    }
    publish_keyboard_backend_state(key_devs, unreadable);
}

fn init_discovery() -> Discovery {
    if let Some(state) = UdevState::new() {
        return Discovery::Udev(state);
    }
    if let Some(watch) = InotifyWatch::new() {
        warn!("linux evdev falling back to inotify gamepad discovery; udev unavailable");
        return Discovery::Inotify(watch);
    }
    warn!("linux evdev has no hotplug discovery backend; startup enumeration only");
    Discovery::None
}

pub fn run(
    emit_pad: impl FnMut(PadEvent),
    emit_sys: impl FnMut(GpSystemEvent),
    emit_key: impl FnMut(RawKeyboardEvent),
    host: BackendHost,
) {
    run_inner(true, emit_pad, emit_sys, emit_key, host);
}

pub fn run_pad_only(
    emit_pad: impl FnMut(PadEvent),
    emit_sys: impl FnMut(GpSystemEvent),
    host: BackendHost,
) {
    run_inner(false, emit_pad, emit_sys, |_| {}, host);
}

fn run_inner(
    scan_keyboards: bool,
    mut emit_pad: impl FnMut(PadEvent),
    mut emit_sys: impl FnMut(GpSystemEvent),
    mut emit_key: impl FnMut(RawKeyboardEvent),
    host: BackendHost,
) {
    let _thread_policy = host.boost_input_thread();
    let discovery = init_discovery();
    let mut devs: Vec<Dev> = Vec::new();
    let mut key_devs: Vec<KeyDev> = Vec::new();
    let mut unreadable: Vec<String> = Vec::new();
    let mut fallback = FallbackScratch::default();
    let mut keyboard_startup = KeyboardStartupStats::default();
    let mut id_by_uuid: HashMap<[u8; 16], PadId> = HashMap::new();

    match &discovery {
        Discovery::Udev(state) => {
            for spec in state.enumerate_specs() {
                match spec.class {
                    DevClass::Pad => {
                        add_dev_if_new(spec, &mut devs, &mut id_by_uuid, true, &mut emit_sys, host)
                    }
                    DevClass::Keyboard if scan_keyboards => add_key_dev_if_new(
                        spec,
                        &mut key_devs,
                        &mut unreadable,
                        Some(&mut keyboard_startup),
                    ),
                    DevClass::Keyboard => {}
                }
            }
        }
        Discovery::Inotify(_) | Discovery::None => {
            scan_fallback(&mut fallback, &devs, &key_devs);
            for spec in fallback.specs.drain(..) {
                match spec.class {
                    DevClass::Pad => {
                        add_dev_if_new(spec, &mut devs, &mut id_by_uuid, true, &mut emit_sys, host)
                    }
                    DevClass::Keyboard if scan_keyboards => add_key_dev_if_new(
                        spec,
                        &mut key_devs,
                        &mut unreadable,
                        Some(&mut keyboard_startup),
                    ),
                    DevClass::Keyboard => {}
                }
            }
        }
    }
    publish_keyboard_backend_state(&key_devs, &unreadable);
    if scan_keyboards {
        log_keyboard_startup(&keyboard_startup);
    }

    emit_sys(GpSystemEvent::StartupComplete);

    let mut buf: [MaybeUninit<InputEventRaw>; 64] = [MaybeUninit::uninit(); 64];
    // SAFETY: `buf` is an array of `MaybeUninit<InputEventRaw>`, so viewing its
    // backing storage as a mutable byte slice of the same size is valid for reads
    // into the uninitialized buffer.
    let buf_bytes = unsafe {
        std::slice::from_raw_parts_mut(
            buf.as_mut_ptr().cast::<u8>(),
            buf.len() * size_of::<InputEventRaw>(),
        )
    };
    let mut pollfds = Vec::with_capacity(17);
    let mut hotplug = Vec::with_capacity(16);
    let mut remove = Vec::with_capacity(16);
    let mut key_remove = Vec::with_capacity(16);
    // `poll` refreshes `revents`; the registered descriptors and offsets stay
    // valid until device discovery changes the watched topology.
    let discovery_pollfd = match &discovery {
        Discovery::Udev(state) => Some(state.monitor.pollfd()),
        Discovery::Inotify(watch) => Some(watch.pollfd()),
        Discovery::None => None,
    };
    let (mut dev_offset, mut key_offset) = poll_registration::rebuild(
        discovery_pollfd,
        devs.iter().map(|dev| dev.file.as_raw_fd()),
        key_devs.iter().map(|dev| dev.file.as_raw_fd()),
        &mut pollfds,
        |fd| PollFd {
            fd,
            events: POLLIN,
            revents: 0,
        },
    );

    loop {
        hotplug.clear();
        remove.clear();
        key_remove.clear();

        let poll_ptr = if pollfds.is_empty() {
            std::ptr::null_mut()
        } else {
            pollfds.as_mut_ptr()
        };
        // SAFETY: `poll_ptr` is either null for an empty set or points to the
        // first element of `pollfds`, which remains allocated for the duration of
        // the call.
        let rc = unsafe { poll(poll_ptr, pollfds.len(), -1) };
        if rc < 0 {
            continue;
        }
        let mut receipt = ReceiptTime::new();

        let mut fallback_refresh = false;
        if dev_offset == 1 {
            let revents = pollfds[0].revents;
            if (revents & (POLLERR | POLLHUP | POLLNVAL)) != 0 {
                warn!("linux evdev discovery fd reported poll error");
            }
            if (revents & POLLIN) != 0 {
                match &discovery {
                    Discovery::Udev(state) => state.monitor.collect_hotplug(&mut hotplug),
                    Discovery::Inotify(watch) => {
                        watch.drain();
                        fallback_refresh = true;
                    }
                    Discovery::None => {}
                }
            }
        }

        for i in 0..devs.len() {
            let revents = pollfds[i + dev_offset].revents;
            if (revents & (POLLERR | POLLHUP | POLLNVAL)) != 0 {
                remove.push(i);
                continue;
            }
            if (revents & POLLIN) == 0 {
                continue;
            }

            let fd = pollfds[i + dev_offset].fd;
            let dev = &mut devs[i];
            loop {
                let n = match read_evdev_batch(fd, buf_bytes) {
                    ReadBatch::Bytes(n) => n,
                    ReadBatch::WouldBlock => break,
                    ReadBatch::ClosedOrError => {
                        remove.push(i);
                        break;
                    }
                };
                let count = (n / size_of::<InputEventRaw>()).min(buf.len());

                for event in buf.iter().take(count) {
                    // SAFETY: `count` is derived from the number of bytes returned by
                    // `read`, so the first `count` entries of `buf` were initialized by
                    // the kernel in this iteration.
                    let ev = unsafe { event.assume_init() };
                    if ev.type_ == EV_SYN {
                        continue;
                    }
                    if ev.type_ == EV_KEY {
                        if ev.value == 2 {
                            continue;
                        }
                        let (event_timestamp, event_host_nanos) =
                            receipt.event_time(host, i64::from(ev.tv_sec), i64::from(ev.tv_usec));
                        let pressed = ev.value != 0;
                        emit_pad(PadEvent::RawButton {
                            id: dev.id,
                            timestamp: event_timestamp,
                            host_nanos: event_host_nanos,
                            code: PadCode(code_u32(ev.type_, ev.code)),
                            uuid: dev.uuid,
                            value: if pressed { 1.0 } else { 0.0 },
                            pressed,
                        });
                        continue;
                    }
                    if ev.type_ != EV_ABS {
                        continue;
                    }
                    let (event_timestamp, event_host_nanos) =
                        receipt.event_time(host, i64::from(ev.tv_sec), i64::from(ev.tv_usec));

                    emit_abs_event(
                        dev,
                        ev.code,
                        ev.value,
                        event_timestamp,
                        event_host_nanos,
                        &mut emit_pad,
                    );
                }
                if n < buf_bytes.len() {
                    break;
                }
            }
        }

        for i in 0..key_devs.len() {
            let revents = pollfds[i + key_offset].revents;
            if (revents & (POLLERR | POLLHUP | POLLNVAL)) != 0 {
                key_remove.push(i);
                continue;
            }
            if (revents & POLLIN) == 0 {
                continue;
            }

            let fd = pollfds[i + key_offset].fd;
            loop {
                let n = match read_evdev_batch(fd, buf_bytes) {
                    ReadBatch::Bytes(n) => n,
                    ReadBatch::WouldBlock => break,
                    ReadBatch::ClosedOrError => {
                        key_remove.push(i);
                        break;
                    }
                };
                let count = (n / size_of::<InputEventRaw>()).min(buf.len());

                for event in buf.iter().take(count) {
                    // SAFETY: `count` is derived from the number of bytes returned by
                    // `read`, so the first `count` entries of `buf` were initialized by
                    // the kernel in this iteration.
                    let ev = unsafe { event.assume_init() };
                    if ev.type_ != EV_KEY {
                        continue;
                    }
                    let pressed = ev.value != 0;
                    if !keyboard_backend_active() || !keyboard_edge_captured(pressed) {
                        continue;
                    }
                    let Some(code) = KeyCode::from_evdev_code(ev.code) else {
                        continue;
                    };
                    let repeat = ev.value == 2;
                    let (event_timestamp, event_host_nanos) =
                        receipt.event_time(host, i64::from(ev.tv_sec), i64::from(ev.tv_usec));
                    emit_key(RawKeyboardEvent {
                        code,
                        pressed,
                        repeat,
                        timestamp: event_timestamp,
                        host_nanos: event_host_nanos,
                    });
                }
                if n < buf_bytes.len() {
                    break;
                }
            }
        }

        let topology_changed =
            fallback_refresh || !hotplug.is_empty() || !remove.is_empty() || !key_remove.is_empty();
        // Polling appends each device index at most once, in ascending order.
        for &idx in remove.iter().rev() {
            let dev = devs.swap_remove(idx);
            disconnect_dev(dev, &mut emit_pad, &mut emit_sys, host);
        }
        // Ordinary input does not change keyboard presence.
        for &idx in key_remove.iter().rev() {
            key_devs.swap_remove(idx);
            publish_keyboard_backend_state(&key_devs, &unreadable);
        }

        for event in hotplug.drain(..) {
            match event {
                HotplugEvent::Add(spec) => match spec.class {
                    DevClass::Pad => {
                        add_dev_if_new(spec, &mut devs, &mut id_by_uuid, false, &mut emit_sys, host)
                    }
                    DevClass::Keyboard if scan_keyboards => {
                        add_key_dev_if_new(spec, &mut key_devs, &mut unreadable, None)
                    }
                    DevClass::Keyboard => {}
                },
                HotplugEvent::Remove(path) => {
                    remove_dev_by_path(
                        &path,
                        &mut devs,
                        &mut key_devs,
                        &mut unreadable,
                        &mut emit_pad,
                        &mut emit_sys,
                        host,
                    );
                }
            }
        }
        if fallback_refresh {
            refresh_fallback(
                &mut devs,
                &mut key_devs,
                &mut unreadable,
                &mut id_by_uuid,
                &mut fallback,
                scan_keyboards,
                &mut emit_pad,
                &mut emit_sys,
                host,
            );
        }
        if topology_changed {
            publish_keyboard_backend_state(&key_devs, &unreadable);
            (dev_offset, key_offset) = poll_registration::rebuild(
                discovery_pollfd,
                devs.iter().map(|dev| dev.file.as_raw_fd()),
                key_devs.iter().map(|dev| dev.file.as_raw_fd()),
                &mut pollfds,
                |fd| PollFd {
                    fd,
                    events: POLLIN,
                    revents: 0,
                },
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use deadlib_platform::input::PadDir;
    use std::time::Instant;

    fn test_host() -> BackendHost {
        BackendHost::new(
            |_, _| 0,
            |_, _| false,
            || 42,
            |_| None,
            crate::backend::InputThreadPolicy::none,
        )
    }

    fn test_dev(axis_fix: bool) -> Dev {
        Dev {
            id: PadId(7),
            uuid: [8; 16],
            name: "PSX adapter".to_owned(),
            path: "/dev/null".to_owned(),
            file: std::fs::File::open("/dev/null").unwrap(),
            directions: DirectionState::default(),
            axis_ranges: if axis_fix {
                [AxisRange::new(0, 255); 2]
            } else {
                [None; 2]
            },
        }
    }

    #[test]
    fn axis_fix_off_preserves_raw_axis_and_existing_hats() {
        let mut dev = test_dev(false);
        let timestamp = Instant::now();
        let mut events = Vec::new();
        for (code, value) in [(ABS_X, 0), (ABS_Y, 255), (ABS_HAT0X, -1)] {
            emit_abs_event(&mut dev, code, value, timestamp, 123, &mut |event| {
                events.push(event);
            });
        }
        assert_eq!(events.len(), 4);
        for (event, expected_code, expected_value) in [
            (&events[0], ABS_X, 0.0),
            (&events[1], ABS_Y, 255.0),
            (&events[2], ABS_HAT0X, -1.0),
        ] {
            assert!(matches!(
                event,
                PadEvent::RawAxis { id, timestamp: at, host_nanos: 123, code, uuid, value }
                    if *id == PadId(7) && *at == timestamp && *uuid == [8; 16]
                        && *code == PadCode(code_u32(EV_ABS, expected_code))
                        && *value == expected_value
            ));
        }
        assert!(matches!(
            events[3],
            PadEvent::Dir { id: PadId(7), timestamp: at, host_nanos: 123, dir: PadDir::Left, pressed: true }
                if at == timestamp
        ));
    }

    #[test]
    fn axis_fix_routes_full_opposite_sequence_with_raw_identity_and_time() {
        let mut dev = test_dev(true);
        let timestamp = Instant::now();
        let mut raw = Vec::new();
        let mut edges = Vec::new();
        for (code, value) in [
            (ABS_X, 0),
            (ABS_X, 128),
            (ABS_X, 255),
            (ABS_X, 127),
            (ABS_Y, 128),
            (ABS_RX, 128),
        ] {
            emit_abs_event(
                &mut dev,
                code,
                value,
                timestamp,
                123,
                &mut |event| match event {
                    PadEvent::RawAxis {
                        id,
                        timestamp: at,
                        host_nanos,
                        code,
                        uuid,
                        value,
                    } => {
                        assert_eq!(
                            (id, at, host_nanos, uuid),
                            (PadId(7), timestamp, 123, [8; 16])
                        );
                        raw.push((code, value));
                    }
                    PadEvent::Dir {
                        id,
                        timestamp: at,
                        host_nanos,
                        dir,
                        pressed,
                    } => {
                        assert_eq!((id, at, host_nanos), (PadId(7), timestamp, 123));
                        edges.push((dir, pressed));
                    }
                    other => panic!("unexpected event: {other:?}"),
                },
            );
        }
        assert_eq!(
            raw,
            vec![
                (PadCode(code_u32(EV_ABS, ABS_X)), 0.0),
                (PadCode(code_u32(EV_ABS, ABS_X)), 128.0),
                (PadCode(code_u32(EV_ABS, ABS_X)), 255.0),
                (PadCode(code_u32(EV_ABS, ABS_X)), 127.0),
                (PadCode(code_u32(EV_ABS, ABS_Y)), 128.0),
                (PadCode(code_u32(EV_ABS, ABS_RX)), 128.0),
            ]
        );
        assert_eq!(
            edges,
            vec![
                (PadDir::Left, true),
                (PadDir::Right, true),
                (PadDir::Left, false),
                (PadDir::Right, false),
                (PadDir::Up, true),
                (PadDir::Down, true),
            ]
        );
    }

    #[test]
    fn absent_axis_ioctl_does_not_invent_a_range() {
        assert_eq!(size_of::<InputAbsInfo>(), 24);
        assert_eq!(eviocgabs(ABS_X) as u32, 0x8018_4540);
        assert_eq!(eviocgabs(ABS_Y) as u32, 0x8018_4541);
        let file = std::fs::File::open("/dev/null").unwrap();
        assert!(axis_range(&file, ABS_X).is_none());
        assert!(axis_range(&file, ABS_Y).is_none());
    }

    #[test]
    fn removal_releases_each_held_direction_before_disconnect() {
        let mut dev = test_dev(true);
        let timestamp = Instant::now();
        for (code, value) in [(ABS_X, 128), (ABS_Y, 128), (ABS_HAT0X, -1)] {
            emit_abs_event(&mut dev, code, value, timestamp, 123, &mut |_| {});
        }
        let mut devs = vec![dev];
        let mut key_devs = Vec::new();
        let mut unreadable = Vec::new();
        let releases = std::cell::RefCell::new(Vec::new());
        let disconnected = std::cell::Cell::new(false);
        let before = Instant::now();
        remove_dev_by_path(
            "/dev/null",
            &mut devs,
            &mut key_devs,
            &mut unreadable,
            &mut |event| {
                let PadEvent::Dir {
                    id,
                    timestamp,
                    host_nanos,
                    dir,
                    pressed,
                } = event
                else {
                    panic!("unexpected non-direction release");
                };
                assert_eq!(id, PadId(7));
                assert_eq!(host_nanos, 42);
                assert!(timestamp >= before && timestamp <= Instant::now());
                assert!(!pressed);
                releases.borrow_mut().push(dir);
            },
            &mut |event| {
                assert_eq!(
                    *releases.borrow(),
                    vec![PadDir::Up, PadDir::Down, PadDir::Left, PadDir::Right]
                );
                assert!(matches!(
                    event,
                    GpSystemEvent::Disconnected {
                        id: PadId(7),
                        backend: PadBackend::LinuxEvdev,
                        initial: false,
                        ..
                    }
                ));
                disconnected.set(true);
            },
            test_host(),
        );
        assert!(devs.is_empty());
        assert!(disconnected.get());
    }

    #[test]
    fn keyboard_removal_publishes_ownership_without_poll_refresh() {
        // The last node is a joystick with keys, so it is in both lists.
        let mut devs = vec![test_dev(false)];
        let mut key_devs: Vec<_> = ["first", "/dev/null"]
            .into_iter()
            .map(|path| KeyDev {
                path: path.to_owned(),
                file: std::fs::File::open("/dev/null").unwrap(),
            })
            .collect();
        let mut unreadable = vec!["locked".to_owned()];
        publish_keyboard_backend_state(&key_devs, &unreadable);
        assert!(
            !keyboard_backend_active(),
            "an unreadable keyboard keeps window events"
        );
        let mut owner = keyboard_owner();
        let disconnected = std::cell::Cell::new(false);
        for (path, expected_active) in [
            ("missing", false),
            ("locked", true),
            ("first", true),
            ("/dev/null", false),
        ] {
            remove_dev_by_path(
                path,
                &mut devs,
                &mut key_devs,
                &mut unreadable,
                &mut |_| panic!("removal must not emit pad input"),
                &mut |event| {
                    assert_eq!(path, "/dev/null", "only the joystick is a pad");
                    assert!(matches!(event, GpSystemEvent::Disconnected { .. }));
                    disconnected.set(true);
                },
                test_host(),
            );
            let now = keyboard_owner();
            assert_eq!(now.evdev, expected_active, "after removing {path}");
            if now.evdev == owner.evdev {
                assert_eq!(now.since_nanos, owner.since_nanos, "no switch at {path}");
            } else {
                assert!(now.since_nanos > owner.since_nanos, "switch at {path}");
            }
            owner = now;
        }
        assert!(devs.is_empty() && disconnected.get());
        assert!(key_devs.is_empty());
        assert!(unreadable.is_empty());
    }

    #[test]
    fn joystick_with_keys_yields_a_pad_and_a_keyboard() {
        let mut specs = Vec::new();
        let classes = [Some(DevClass::Pad), Some(DevClass::Keyboard)];
        for_each_spec("/dev/input/event0", classes, |spec| specs.push(spec));
        let mut classes: Vec<_> = specs.iter().map(|spec| spec.class).collect();
        classes.sort();
        assert_eq!(classes, [DevClass::Pad, DevClass::Keyboard]);
        assert!(specs.iter().all(|spec| spec.path == "/dev/input/event0"));

        specs.clear();
        for_each_spec(
            "/dev/input/event0",
            [None, Some(DevClass::Keyboard)],
            |spec| specs.push(spec),
        );
        assert_eq!(specs.len(), 1);
        assert_eq!(specs[0].class, DevClass::Keyboard);

        specs.clear();
        for_each_spec("/dev/input/event0", [None; 2], |spec| specs.push(spec));
        assert!(specs.is_empty());
    }

    fn key_spec(path: &str) -> DevSpec {
        DevSpec {
            class: DevClass::Keyboard,
            path: path.to_owned(),
            name: "Test keyboard".to_owned(),
            uuid: [1; 16],
            vendor_id: None,
            product_id: None,
        }
    }

    #[test]
    fn unreadable_keyboard_is_kept_until_it_opens() {
        use std::os::unix::fs::PermissionsExt;

        let path = std::env::temp_dir().join(format!("deadsync-evdev-{}", std::process::id()));
        std::fs::write(&path, b"").unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o000)).unwrap();
        let node = path.to_string_lossy().into_owned();
        let mut unreadable = Vec::new();
        let mut stats = KeyboardStartupStats::default();
        let locked = open_key_dev(key_spec(&node), &mut unreadable, Some(&mut stats));
        // Root ignores the mode.
        if locked.is_none() {
            assert_eq!(unreadable, std::slice::from_ref(&node));
            assert_eq!((stats.unreadable, stats.permission_denied), (1, 1));
            assert!(open_key_dev(key_spec(&node), &mut unreadable, None).is_none());
            assert_eq!(
                unreadable.len(),
                1,
                "a retry must not record the node twice"
            );
        }
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600)).unwrap();
        assert!(open_key_dev(key_spec(&node), &mut unreadable, None).is_some());
        assert!(
            unreadable.is_empty(),
            "a node that opens is no longer unreadable"
        );
        std::fs::remove_file(&path).unwrap();

        assert!(open_key_dev(key_spec(&node), &mut unreadable, None).is_none());
        assert!(unreadable.is_empty(), "a vanished node is not unreadable");
    }

    #[test]
    fn removed_device_errors_are_not_unreadable_keyboards() {
        for (errno, vanished) in [
            (2, true),
            (ENODEV, true),
            (ENXIO, true),
            (13, false),
            (5, false),
        ] {
            assert_eq!(
                node_vanished(&std::io::Error::from_raw_os_error(errno)),
                vanished,
                "errno {errno}"
            );
        }
    }

    #[test]
    fn released_keys_pass_while_capture_is_off() {
        for (state, press, release) in [
            (0, false, false),
            (CAPTURE_ENABLED, false, false),
            (WINDOW_FOCUSED, false, true),
            (CAPTURE_ACTIVE, true, true),
        ] {
            assert_eq!(
                edge_captured(state, true),
                press,
                "press with state {state}"
            );
            assert_eq!(
                edge_captured(state, false),
                release,
                "release with state {state}"
            );
        }
    }

    #[test]
    fn keyboard_capture_flags_gate_presses_and_releases() {
        set_keyboard_capture_enabled(false);
        set_keyboard_window_focused(false);
        assert!(!keyboard_edge_captured(true) && !keyboard_edge_captured(false));
        set_keyboard_window_focused(true);
        assert!(!keyboard_edge_captured(true) && keyboard_edge_captured(false));
        set_keyboard_capture_enabled(true);
        assert!(keyboard_edge_captured(true) && keyboard_edge_captured(false));
        set_keyboard_window_focused(false);
        assert!(!keyboard_edge_captured(true) && !keyboard_edge_captured(false));

        // Restore the process default for other backend tests.
        set_keyboard_capture_enabled(true);
    }

    #[test]
    fn any_device_with_mapped_keys_is_a_keyboard() {
        const KEY_UP: u16 = 103;
        const KEY_LEFT: u16 = 105;
        const KEY_VOLUMEUP: u16 = 115;
        const BTN_LEFT: u16 = 0x110;
        let ev = caps(&[EV_KEY]);
        assert!(sends_mapped_keys(&ev, &caps(&[KEY_UP, KEY_LEFT])));
        assert!(sends_mapped_keys(&ev, &caps(&[KEY_VOLUMEUP])));
        assert!(!sends_mapped_keys(&ev, &caps(&[BTN_LEFT])));
        assert!(!sends_mapped_keys(&caps(&[EV_ABS]), &caps(&[KEY_UP])));
        assert!(!sends_mapped_keys(&ev, &CapabilityBits::default()));
    }

    fn caps(bits: &[u16]) -> CapabilityBits {
        let words_len = bits
            .iter()
            .copied()
            .max()
            .map_or(0usize, |bit| (bit as usize >> 6) + 1);
        let mut words = vec![0u64; words_len];
        for bit in bits {
            words[*bit as usize >> 6] |= 1u64 << (*bit as usize & 63);
        }
        CapabilityBits(words)
    }

    #[test]
    fn detects_dpad_only_controller() {
        let ev = caps(&[EV_KEY]);
        let key = caps(&[BTN_DPAD_UP, BTN_DPAD_RIGHT, BTN_START]);
        let abs = CapabilityBits::default();
        assert!(looks_like_controller(&ev, &key, &abs));
    }

    #[test]
    fn uuid_key_prefers_uniq() {
        assert_eq!(
            uuid_key_from_parts(
                Some("serial-123"),
                Some("usb-0000:00:14.0-1/input0"),
                "Pad",
                Some(0x1234),
                Some(0xabcd),
                "/dev/input/event4",
            ),
            "linux-evdev:uniq:serial-123"
        );
    }

    #[test]
    fn uuid_key_falls_back_to_phys_then_ids() {
        assert_eq!(
            uuid_key_from_parts(
                None,
                Some("usb-0000:00:14.0-1/input0"),
                "Pad",
                Some(0x1234),
                Some(0xabcd),
                "/dev/input/event4",
            ),
            "linux-evdev:phys:usb-0000:00:14.0-1/input0"
        );
        assert_eq!(
            uuid_key_from_parts(
                None,
                None,
                "Pad",
                Some(0x1234),
                Some(0xabcd),
                "/dev/input/event4"
            ),
            "linux-evdev:name:Pad|vid:1234|pid:abcd"
        );
    }
}
