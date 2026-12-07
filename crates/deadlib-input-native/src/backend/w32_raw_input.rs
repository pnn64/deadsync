use super::{
    BackendHost, GpSystemEvent, PadBackend, PadOrderBackend, emit_dir_edges, uuid_from_bytes,
};
use deadlib_platform::input::{KeyCode, PadCode, PadEvent, PadId, RawKeyboardEvent};
use deadlib_hash::FxHashMap;
use deadlib_collection::SmallVec;
use std::collections::{HashMap, hash_map::Entry};
use std::ffi::c_void;
use std::mem::size_of;
use std::ptr;
use std::sync::atomic::{AtomicBool, AtomicIsize, AtomicU8, Ordering};
use std::time::Instant;

use windows_sys::Win32::Devices::HumanInterfaceDevice::{
    HIDP_CAPS, HIDP_STATUS_SUCCESS, HIDP_STATUS_USAGE_NOT_FOUND, HIDP_VALUE_CAPS, HidP_GetCaps,
    HidP_GetSpecificValueCaps, HidP_GetUsageValue, HidP_GetUsages, HidP_GetValueCaps, HidP_Input,
    HidP_MaxUsageListLength,
};
use windows_sys::Win32::Foundation::{HANDLE, HWND, INVALID_HANDLE_VALUE, LPARAM, LRESULT, WPARAM};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    MAPVK_VK_TO_VSC_EX, MapVirtualKeyW, VK_NUMLOCK, VK_SHIFT,
};
use windows_sys::Win32::UI::Input::{
    GetRawInputData, GetRawInputDeviceInfoW, GetRawInputDeviceList, HRAWINPUT, RAWINPUTDEVICE,
    RAWINPUTDEVICELIST, RAWINPUTHEADER, RAWKEYBOARD, RID_DEVICE_INFO, RID_DEVICE_INFO_HID,
    RID_INPUT, RIDEV_DEVNOTIFY, RIDEV_INPUTSINK, RIDEV_NOLEGACY, RIDI_DEVICEINFO, RIDI_DEVICENAME,
    RIDI_PREPARSEDDATA, RIM_TYPEHID, RIM_TYPEKEYBOARD, RegisterRawInputDevices,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CREATESTRUCTW, CreateWindowExW, DefWindowProcW, DispatchMessageW, GWLP_USERDATA, GetMessageW,
    GetWindowLongPtrW, HWND_MESSAGE, MSG, PostQuitMessage, RI_KEY_E0, RI_KEY_E1, RegisterClassExW,
    SetWindowLongPtrW, TranslateMessage, WM_CREATE, WM_DESTROY, WM_INPUT, WM_INPUT_DEVICE_CHANGE,
    WM_KEYDOWN, WM_KEYUP, WM_SYSKEYDOWN, WM_SYSKEYUP, WNDCLASSEXW,
};

const USAGE_PAGE_GENERIC: u16 = 0x01;
const USAGE_JOYSTICK: u16 = 0x04;
const USAGE_GAMEPAD: u16 = 0x05;
const USAGE_GENERIC_KEYBOARD: u16 = 0x06;
const USAGE_MULTI_AXIS: u16 = 0x08;

const USAGE_PAGE_BUTTON: u16 = 0x09;
const USAGE_HAT_SWITCH: u16 = 0x39;

const GIDC_ARRIVAL_U32: usize = 1;
const GIDC_REMOVAL_U32: usize = 2;
const RAW_KEY_HELD_SLOTS: usize = 3 * 256;
const WIN_SC_SHIFT: u16 = 0x0010;
const WIN_SC_NUMLOCK: u16 = 0x0045;
const WIN_SC_IGNORE_PAUSE_PREFIX: u16 = 0xe11d;
const WIN_SC_IGNORE_PRTSC_PREFIX: u16 = 0xe02a;

static WINDOW_FOCUSED: AtomicBool = AtomicBool::new(false);
static CAPTURE_ENABLED: AtomicBool = AtomicBool::new(false);
static RAW_INPUT_HWND: AtomicIsize = AtomicIsize::new(0);
const KEYBOARD_CAPTURE_DISABLED: u8 = 0;
const KEYBOARD_CAPTURE_ENABLED: u8 = 1;
const KEYBOARD_CAPTURE_UNKNOWN: u8 = 2;
static REGISTERED_KEYBOARD_CAPTURE: AtomicU8 = AtomicU8::new(KEYBOARD_CAPTURE_UNKNOWN);

struct Dev {
    id: PadId,
    name: String,
    vendor_id: Option<u16>,
    product_id: Option<u16>,
    uuid: [u8; 16],
    preparsed: Vec<u8>,
    max_buttons: u32,
    buttons_prev: Box<[u16]>,
    buttons_prev_len: usize,
    buttons_now: Box<[u16]>,
    hat_min: i32,
    hat_max: i32,
    dir: [bool; 4],
    last_report: Vec<u8>,
}

struct Ctx {
    host: BackendHost,
    emit_pad: Box<dyn FnMut(PadEvent) + Send>,
    emit_sys: Box<dyn FnMut(GpSystemEvent) + Send>,
    emit_key: Box<dyn FnMut(RawKeyboardEvent) + Send>,
    devices: FxHashMap<isize, Dev>,
    id_by_uuid: HashMap<[u8; 16], PadId>,
    refs_by_uuid: HashMap<[u8; 16], u32>,
    buf: Vec<u8>,
    held: [bool; RAW_KEY_HELD_SLOTS],
    enable_pad: bool,
}

impl Ctx {
    #[inline(always)]
    fn emit_connected(&mut self, dev: &Dev, initial: bool) {
        (self.emit_sys)(GpSystemEvent::Connected {
            name: dev.name.clone(),
            id: dev.id,
            vendor_id: dev.vendor_id,
            product_id: dev.product_id,
            backend: PadBackend::WindowsRawInput,
            initial,
        });
    }

    #[inline(always)]
    fn emit_disconnected(&mut self, dev: &Dev, initial: bool) {
        (self.emit_sys)(GpSystemEvent::Disconnected {
            name: dev.name.clone(),
            id: dev.id,
            backend: PadBackend::WindowsRawInput,
            initial,
        });
    }
}

#[cold]
fn warn_win32(label: &str, err: &std::io::Error) {
    deadlib_log::warn!("Windows Raw Input {label} failed ({err})");
}

#[cold]
fn emit_startup_complete(ctx: &mut Ctx) {
    if ctx.enable_pad {
        (ctx.emit_sys)(GpSystemEvent::StartupComplete);
    }
}

#[cold]
fn disable_backend(ctx: &mut Ctx, label: &str, err: std::io::Error) {
    RAW_INPUT_HWND.store(0, Ordering::Release);
    REGISTERED_KEYBOARD_CAPTURE.store(KEYBOARD_CAPTURE_UNKNOWN, Ordering::Release);
    deadlib_log::warn!("Windows Raw Input {label} failed ({err}); backend disabled");
    emit_startup_complete(ctx);
}

#[inline(always)]
pub fn set_window_focused(focused: bool) {
    WINDOW_FOCUSED.store(focused, Ordering::Relaxed);
}

#[inline(always)]
pub fn set_capture_enabled(enabled: bool) {
    let registered = REGISTERED_KEYBOARD_CAPTURE.load(Ordering::Acquire);
    if !keyboard_capture_sync_needed(CAPTURE_ENABLED.load(Ordering::Relaxed), registered, enabled) {
        return;
    }
    CAPTURE_ENABLED.store(enabled, Ordering::Relaxed);
    let hwnd = RAW_INPUT_HWND.load(Ordering::Acquire) as HWND;
    if !hwnd.is_null() {
        sync_keyboard_registration(hwnd);
    }
}

#[inline(always)]
const fn keyboard_capture_state(enabled: bool) -> u8 {
    if enabled {
        KEYBOARD_CAPTURE_ENABLED
    } else {
        KEYBOARD_CAPTURE_DISABLED
    }
}

#[inline(always)]
const fn keyboard_capture_sync_needed(current: bool, registered: u8, requested: bool) -> bool {
    current != requested || registered != keyboard_capture_state(requested)
}

#[inline(always)]
fn sync_keyboard_registration(hwnd: HWND) -> bool {
    let enabled = CAPTURE_ENABLED.load(Ordering::Relaxed);
    let desired = keyboard_capture_state(enabled);
    if REGISTERED_KEYBOARD_CAPTURE.load(Ordering::Acquire) == desired {
        return true;
    }
    if register_keyboard(hwnd, enabled) {
        REGISTERED_KEYBOARD_CAPTURE.store(desired, Ordering::Release);
        return true;
    }
    false
}

#[inline(always)]
fn register_keyboard(hwnd: HWND, capture_enabled: bool) -> bool {
    let mut flags = RIDEV_INPUTSINK;
    if capture_enabled {
        flags |= RIDEV_NOLEGACY;
    }
    let devices = [RAWINPUTDEVICE {
        usUsagePage: USAGE_PAGE_GENERIC,
        usUsage: USAGE_GENERIC_KEYBOARD,
        dwFlags: flags,
        hwndTarget: hwnd,
    }];
    // SAFETY: `devices` points to a fixed stack array that lives for the duration
    // of the call, and `hwnd` is the message-only window created by this backend.
    unsafe {
        if RegisterRawInputDevices(
            devices.as_ptr(),
            devices.len() as u32,
            size_of::<RAWINPUTDEVICE>() as u32,
        ) == 0
        {
            warn_win32("keyboard registration", &std::io::Error::last_os_error());
            false
        } else {
            true
        }
    }
}

#[inline(always)]
fn register_controllers(hwnd: HWND) -> bool {
    let devices = [
        RAWINPUTDEVICE {
            usUsagePage: USAGE_PAGE_GENERIC,
            usUsage: USAGE_JOYSTICK,
            dwFlags: RIDEV_DEVNOTIFY | RIDEV_INPUTSINK,
            hwndTarget: hwnd,
        },
        RAWINPUTDEVICE {
            usUsagePage: USAGE_PAGE_GENERIC,
            usUsage: USAGE_GAMEPAD,
            dwFlags: RIDEV_DEVNOTIFY | RIDEV_INPUTSINK,
            hwndTarget: hwnd,
        },
        RAWINPUTDEVICE {
            usUsagePage: USAGE_PAGE_GENERIC,
            usUsage: USAGE_MULTI_AXIS,
            dwFlags: RIDEV_DEVNOTIFY | RIDEV_INPUTSINK,
            hwndTarget: hwnd,
        },
    ];
    // SAFETY: `devices` points to a fixed stack array that lives for the duration
    // of the call, and `hwnd` is the message-only window created by this backend.
    unsafe {
        if RegisterRawInputDevices(
            devices.as_ptr(),
            devices.len() as u32,
            size_of::<RAWINPUTDEVICE>() as u32,
        ) == 0
        {
            warn_win32("controller registration", &std::io::Error::last_os_error());
            false
        } else {
            true
        }
    }
}

#[inline(always)]
const fn scancode_slot(scancode: u16) -> usize {
    let page = match scancode & 0xff00 {
        0xe000 => 1,
        0xe100 => 2,
        _ => 0,
    };
    page * 256 + (scancode as usize & 0x00ff)
}

#[inline(always)]
fn keyboard_scancode(keyboard: RAWKEYBOARD) -> u16 {
    let flags = u32::from(keyboard.Flags);
    let extension = if flags & RI_KEY_E0 != 0 {
        0xe000
    } else if flags & RI_KEY_E1 != 0 {
        0xe100
    } else {
        0x0000
    };
    if keyboard.MakeCode == 0 {
        // SAFETY: `MapVirtualKeyW` takes only scalar arguments and returns the
        // current OS mapping for the provided virtual key code.
        unsafe { MapVirtualKeyW(u32::from(keyboard.VKey), MAPVK_VK_TO_VSC_EX) as u16 }
    } else {
        keyboard.MakeCode | extension
    }
}

#[inline(always)]
fn raw_keyboard_code(keyboard: RAWKEYBOARD) -> Option<(KeyCode, usize)> {
    let scancode = keyboard_scancode(keyboard);
    if matches!(
        scancode,
        WIN_SC_IGNORE_PAUSE_PREFIX | WIN_SC_IGNORE_PRTSC_PREFIX
    ) {
        return None;
    }

    let code = if keyboard.VKey == VK_NUMLOCK {
        KeyCode::NumLock
    } else {
        KeyCode::from_windows_scancode(scancode)?
    };

    if keyboard.VKey == VK_SHIFT
        && matches!(
            code,
            KeyCode::NumpadDecimal
                | KeyCode::Numpad0
                | KeyCode::Numpad1
                | KeyCode::Numpad2
                | KeyCode::Numpad3
                | KeyCode::Numpad4
                | KeyCode::Numpad5
                | KeyCode::Numpad6
                | KeyCode::Numpad7
                | KeyCode::Numpad8
                | KeyCode::Numpad9
        )
    {
        return None;
    }

    let slot = scancode_slot(if keyboard.VKey == VK_NUMLOCK {
        WIN_SC_NUMLOCK
    } else if keyboard.VKey == VK_SHIFT && scancode == 0 {
        WIN_SC_SHIFT
    } else {
        scancode
    });
    Some((code, slot))
}

#[inline(always)]
const fn is_controller_usage(usage_page: u16, usage: u16) -> bool {
    usage_page == USAGE_PAGE_GENERIC
        && matches!(usage, USAGE_JOYSTICK | USAGE_GAMEPAD | USAGE_MULTI_AXIS)
}

#[inline(always)]
fn hkey(h: HANDLE) -> isize {
    h as isize
}

fn wide_to_string(mut v: Vec<u16>) -> String {
    while matches!(v.last(), Some(0)) {
        v.pop();
    }
    String::from_utf16_lossy(&v)
}

/// Reads the USB serial number string for a HID device interface path.
///
/// The path comes from `RIDI_DEVICENAME` and is itself openable. Opening with
/// zero desired access lets us query even devices held open exclusively
/// elsewhere. `HidD_GetSerialNumberString` walks to the USB iSerialNumber, so
/// it recovers a serial even for composite devices whose interface path is
/// topology-derived. Returns `None` on any failure or an empty/whitespace
/// serial.
fn read_device_serial(device_path: &str) -> Option<String> {
    use windows_sys::Win32::Devices::HumanInterfaceDevice::HidD_GetSerialNumberString;
    use windows_sys::Win32::Foundation::CloseHandle;
    use windows_sys::Win32::Storage::FileSystem::{
        CreateFileW, FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING,
    };

    let mut wide: Vec<u16> = device_path.encode_utf16().collect();
    wide.push(0);

    // SAFETY: `wide` is a NUL-terminated UTF-16 string that outlives the call,
    // and all other arguments are plain values or null pointers.
    let handle = unsafe {
        CreateFileW(
            wide.as_ptr(),
            0,
            FILE_SHARE_READ | FILE_SHARE_WRITE,
            ptr::null(),
            OPEN_EXISTING,
            0,
            ptr::null_mut(),
        )
    };
    if handle.is_null() || handle == INVALID_HANDLE_VALUE {
        return None;
    }

    let mut buf = [0u16; 256];
    // SAFETY: `handle` is an open HID device, and `buf` is writable storage; the
    // length is passed in bytes as required by HidD_GetSerialNumberString.
    let ok = unsafe {
        HidD_GetSerialNumberString(
            handle,
            buf.as_mut_ptr().cast::<c_void>(),
            (buf.len() * size_of::<u16>()) as u32,
        )
    };

    // SAFETY: `handle` was opened above and is not used after being closed.
    let _ = unsafe { CloseHandle(handle) };

    if ok == 0 {
        return None;
    }
    let len = buf.iter().position(|c| *c == 0).unwrap_or(buf.len());
    let serial = String::from_utf16_lossy(&buf[..len]);
    let serial = serial.trim();
    (!serial.is_empty()).then(|| serial.to_owned())
}

/// Derives the persisted identity uuid for a Raw Input pad.
///
/// When the device exposes a USB serial the uuid is derived from
/// vendor/product/serial so the pad keeps the same `PadId` regardless of which
/// USB port it is plugged into. Serial-less devices fall back to a hash of the
/// (port-bound) interface path, which only stays stable across relaunches on
/// the same port. Kept as a free function so the port-independence rule is unit
/// testable without any HID hardware.
#[inline(always)]
fn rawinput_uuid(vendor: u16, product: u16, serial: Option<&str>, name: &str) -> [u8; 16] {
    let Some(serial) = serial else {
        return uuid_from_bytes(name.as_bytes());
    };
    // The 26-byte prefix leaves room for 38 inline serial bytes.
    let mut identity = SmallVec::<[u8; 64]>::new();
    identity.reserve_exact(26 + serial.len());
    identity.extend_from_slice(b"rawinput:serial:");
    for value in [vendor, product] {
        for shift in [12, 8, 4, 0] {
            identity.push(b"0123456789abcdef"[usize::from((value >> shift) & 15)]);
        }
        identity.push(b':');
    }
    identity.extend_from_slice(serial.as_bytes());
    uuid_from_bytes(&identity)
}

/// Lower-case hex of a 16-byte uuid, for diagnostic logging only.
fn uuid_hex(uuid: &[u8; 16]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(32);
    for &b in uuid {
        out.push(char::from(HEX[usize::from(b >> 4)]));
        out.push(char::from(HEX[usize::from(b & 15)]));
    }
    out
}

fn get_device_name(h: HANDLE) -> Option<String> {
    // SAFETY: all pointers passed here reference local buffers that stay alive for
    // each Win32 call, and `h` is a device handle reported by Raw Input.
    unsafe {
        let mut size: u32 = 0;
        let _ = GetRawInputDeviceInfoW(h, RIDI_DEVICENAME, ptr::null_mut(), &raw mut size);
        if size == 0 {
            return None;
        }
        let mut buf: Vec<u16> = vec![0u16; size as usize];
        let mut size2 = size;
        let rc = GetRawInputDeviceInfoW(
            h,
            RIDI_DEVICENAME,
            buf.as_mut_ptr().cast::<c_void>(),
            &raw mut size2,
        );
        if rc == u32::MAX {
            return None;
        }
        Some(wide_to_string(buf))
    }
}

fn get_device_info(h: HANDLE) -> Option<RID_DEVICE_INFO_HID> {
    // SAFETY: `info` and `size` are writable stack locals, and `h` is a device
    // handle reported by Raw Input.
    unsafe {
        let mut info = RID_DEVICE_INFO::default();
        info.cbSize = size_of::<RID_DEVICE_INFO>() as u32;
        let mut size = info.cbSize;
        let rc = GetRawInputDeviceInfoW(
            h,
            RIDI_DEVICEINFO,
            ptr::addr_of_mut!(info).cast::<c_void>(),
            &raw mut size,
        );
        if rc == u32::MAX {
            return None;
        }
        if info.dwType != RIM_TYPEHID {
            return None;
        }
        Some(info.Anonymous.hid)
    }
}

fn get_preparsed(h: HANDLE) -> Option<Vec<u8>> {
    // SAFETY: the queried size comes from the first Raw Input call, and the second
    // call writes into the owned `buf` allocation that stays alive for the duration
    // of the call.
    unsafe {
        let mut size: u32 = 0;
        let _ = GetRawInputDeviceInfoW(h, RIDI_PREPARSEDDATA, ptr::null_mut(), &raw mut size);
        if size == 0 {
            return None;
        }
        let mut buf = vec![0u8; size as usize];
        let mut size2 = size;
        let rc = GetRawInputDeviceInfoW(
            h,
            RIDI_PREPARSEDDATA,
            buf.as_mut_ptr().cast::<c_void>(),
            &raw mut size2,
        );
        if rc == u32::MAX {
            return None;
        }
        Some(buf)
    }
}

fn hat_logical_range(preparsed: &[u8]) -> Option<(i32, i32)> {
    if preparsed.is_empty() {
        return None;
    }
    // SAFETY: `preparsed` holds the exact bytes returned by Raw Input for HID
    // preparsed data, and all HID parser calls treat that buffer as read-only for
    // the duration of this function.
    unsafe {
        let pd = preparsed.as_ptr() as isize;

        let mut cap = HIDP_VALUE_CAPS::default();
        let mut len: u16 = 1;
        let status = HidP_GetSpecificValueCaps(
            HidP_Input,
            USAGE_PAGE_GENERIC,
            0,
            USAGE_HAT_SWITCH,
            &raw mut cap,
            &raw mut len,
            pd,
        );
        if status == HIDP_STATUS_SUCCESS && len != 0 {
            return Some((cap.LogicalMin, cap.LogicalMax));
        }

        let mut hid_caps = HIDP_CAPS::default();
        let status = HidP_GetCaps(pd, &raw mut hid_caps);
        if status != HIDP_STATUS_SUCCESS || hid_caps.NumberInputValueCaps == 0 {
            return None;
        }

        let mut value_caps: Vec<HIDP_VALUE_CAPS> =
            vec![HIDP_VALUE_CAPS::default(); hid_caps.NumberInputValueCaps as usize];
        let mut value_len = hid_caps.NumberInputValueCaps;
        let status = HidP_GetValueCaps(HidP_Input, value_caps.as_mut_ptr(), &raw mut value_len, pd);
        if status != HIDP_STATUS_SUCCESS || value_len == 0 {
            return None;
        }

        for cap in value_caps.iter().take(value_len as usize) {
            if cap.UsagePage != USAGE_PAGE_GENERIC {
                continue;
            }
            let has_hat = if cap.IsRange != 0 {
                let r = { cap.Anonymous.Range };
                r.UsageMin <= USAGE_HAT_SWITCH && USAGE_HAT_SWITCH <= r.UsageMax
            } else {
                let nr = { cap.Anonymous.NotRange };
                nr.Usage == USAGE_HAT_SWITCH
            };
            if has_hat {
                return Some((cap.LogicalMin, cap.LogicalMax));
            }
        }
        None
    }
}

fn input_report_capacity(preparsed: &[u8]) -> usize {
    if preparsed.is_empty() {
        return 0;
    }
    // SAFETY: `preparsed` is the read-only preparsed-data blob returned for this
    // device, and `HidP_GetCaps` writes only to the stack-local capabilities.
    unsafe {
        let mut caps = HIDP_CAPS::default();
        let status = HidP_GetCaps(preparsed.as_ptr() as isize, &raw mut caps);
        if status == HIDP_STATUS_SUCCESS {
            usize::from(caps.InputReportByteLength)
        } else {
            0
        }
    }
}

fn add_device(ctx: &mut Ctx, h: HANDLE, initial: bool) {
    let device_key = hkey(h);
    if ctx.devices.contains_key(&device_key) {
        return;
    }

    let Some(hid) = get_device_info(h) else {
        return;
    };
    if !is_controller_usage(hid.usUsagePage, hid.usUsage) {
        return;
    }

    let name = get_device_name(h).unwrap_or_else(|| format!("RawInput:HANDLE({h:?})"));
    let vendor = hid.dwVendorId as u16;
    let product = hid.dwProductId as u16;
    if ctx.host.device_claimed(Some(vendor), Some(product)) {
        deadlib_log::debug!(
            "RawInput: ignoring pad (vid={vendor:04x} pid={product:04x}); claimed by another input provider"
        );
        return;
    }
    // Prefer the USB serial so the pad keeps a stable PadId regardless of which
    // port it is plugged into. Fall back to the (port-bound) interface path when
    // the device exposes no serial.
    let serial = read_device_serial(&name);
    let uuid = rawinput_uuid(vendor, product, serial.as_deref(), &name);

    let id = match ctx.id_by_uuid.entry(uuid) {
        Entry::Occupied(entry) => *entry.get(),
        Entry::Vacant(entry) => {
            // Stable, persisted slot so this pad keeps the same PadId across launches.
            let id = ctx.host.pad_id_for_uuid(PadOrderBackend::RawInput, uuid);
            *entry.insert(id)
        }
    };

    deadlib_log::debug!(
        "RawInput pad connect: name={name:?} vid={vendor:04x} pid={product:04x} serial={} \
         uuid={} PadId={}",
        serial.as_deref().unwrap_or("<none:port-bound-fallback>"),
        uuid_hex(&uuid),
        id.0,
    );

    let refs = match ctx.refs_by_uuid.entry(uuid) {
        Entry::Occupied(mut entry) => {
            let refs = *entry.get();
            *entry.get_mut() = refs.saturating_add(1);
            refs
        }
        Entry::Vacant(entry) => {
            entry.insert(1);
            0
        }
    };

    let preparsed = get_preparsed(h).unwrap_or_default();
    let (hat_min, hat_max) = hat_logical_range(&preparsed).unwrap_or((0, 7));
    let report_capacity = input_report_capacity(&preparsed);
    let max_buttons = if preparsed.is_empty() {
        0
    } else {
        // SAFETY: `preparsed` contains Raw Input preparsed data for this device,
        // and `HidP_MaxUsageListLength` only reads that buffer.
        unsafe {
            HidP_MaxUsageListLength(HidP_Input, USAGE_PAGE_BUTTON, preparsed.as_ptr() as isize)
        }
    };
    let button_cap = max_buttons as usize;

    let dev = Dev {
        id,
        name,
        vendor_id: Some(hid.dwVendorId as u16),
        product_id: Some(hid.dwProductId as u16),
        uuid,
        preparsed,
        max_buttons,
        buttons_prev: vec![0; button_cap].into_boxed_slice(),
        buttons_prev_len: 0,
        buttons_now: vec![0; button_cap].into_boxed_slice(),
        hat_min,
        hat_max,
        dir: [false; 4],
        last_report: Vec::with_capacity(report_capacity),
    };

    if refs == 0 {
        ctx.emit_connected(&dev, initial);
    }
    ctx.devices.insert(device_key, dev);
}

fn remove_device(ctx: &mut Ctx, h: HANDLE) {
    let Some(dev) = ctx.devices.remove(&hkey(h)) else {
        return;
    };

    let emit_disconnected = match ctx.refs_by_uuid.entry(dev.uuid) {
        Entry::Occupied(mut entry) if *entry.get() > 1 => {
            *entry.get_mut() -= 1;
            false
        }
        Entry::Occupied(entry) => {
            entry.remove();
            true
        }
        Entry::Vacant(_) => true,
    };
    if emit_disconnected {
        ctx.emit_disconnected(&dev, false);
    }
}

#[inline(always)]
fn report_is_duplicate(last_report: &[u8], report: &[u8]) -> bool {
    last_report == report
}

#[inline(always)]
fn remember_report(last_report: &mut Vec<u8>, report: &[u8]) {
    last_report.clear();
    last_report.extend_from_slice(report);
}

fn process_hid_reports<F>(
    emit_pad: &mut F,
    dev: &mut Dev,
    buf: &mut [u8],
    size_bytes: usize,
    host: BackendHost,
    sampled_time: Option<(Instant, u64)>,
) where
    F: FnMut(PadEvent),
{
    let Some((reports, report_size)) = hid_report_payload(buf, size_bytes) else {
        return;
    };
    let mut event_time = sampled_time;
    for report in reports.chunks_exact_mut(report_size) {
        if report_is_duplicate(&dev.last_report, report) {
            continue;
        }
        let (timestamp, host_nanos) = *event_time.get_or_insert_with(|| host.sample_time());
        let parsed = process_hid_report(emit_pad, dev, timestamp, host_nanos, report);
        if parsed {
            remember_report(&mut dev.last_report, report);
        } else {
            dev.last_report.clear();
        }
    }
}

fn hid_report_payload(buf: &mut [u8], size_bytes: usize) -> Option<(&mut [u8], usize)> {
    let header_len = size_of::<RAWINPUTHEADER>();
    let message = buf.get_mut(..size_bytes)?;
    let hid = message.get_mut(header_len..)?;
    if hid.len() < 8 {
        return None;
    }
    let (report_header, payload) = hid.split_at_mut(8);
    let dw_size_hid = u32::from_ne_bytes([
        report_header[0],
        report_header[1],
        report_header[2],
        report_header[3],
    ]) as usize;
    let dw_count = u32::from_ne_bytes([
        report_header[4],
        report_header[5],
        report_header[6],
        report_header[7],
    ]) as usize;
    if dw_size_hid == 0 {
        return None;
    }
    let total = dw_size_hid.checked_mul(dw_count)?;
    Some((payload.get_mut(..total)?, dw_size_hid))
}

fn enumerate_existing(ctx: &mut Ctx) {
    // SAFETY: the first call queries the device count, the second fills the owned
    // `list` buffer sized from that count, and all handles come directly from Raw
    // Input.
    unsafe {
        let mut count: u32 = 0;
        let _ = GetRawInputDeviceList(
            ptr::null_mut(),
            &raw mut count,
            size_of::<RAWINPUTDEVICELIST>() as u32,
        );
        if count == 0 {
            return;
        }
        let mut list = vec![RAWINPUTDEVICELIST::default(); count as usize];
        let rc = GetRawInputDeviceList(
            list.as_mut_ptr(),
            &raw mut count,
            size_of::<RAWINPUTDEVICELIST>() as u32,
        );
        if rc == u32::MAX {
            return;
        }
        for item in list {
            if item.dwType != RIM_TYPEHID {
                continue;
            }
            add_device(ctx, item.hDevice, true);
        }
    }
}

#[inline(always)]
fn emit_button_diff<F>(
    emit_pad: &mut F,
    dev: &Dev,
    timestamp: Instant,
    host_nanos: u64,
    now: &[u16],
) where
    F: FnMut(PadEvent),
{
    let prev = &dev.buttons_prev[..dev.buttons_prev_len];
    // Compare equal prefixes four usages at a time. Fixed-size equality can
    // compare each eight-byte block directly, including short held-button lists.
    let common = if prev.len() < 4 {
        0
    } else {
        prev.as_chunks::<4>()
            .0
            .iter()
            .zip(now.as_chunks::<4>().0)
            .take_while(|(a, b)| a == b)
            .count()
            * 4
    };
    let mut a = common;
    let mut b = common;
    while a < prev.len() && b < now.len() {
        let pa = prev[a];
        let nb = now[b];
        if pa == nb {
            a += 1;
            b += 1;
            continue;
        }
        if pa < nb {
            (emit_pad)(PadEvent::RawButton {
                id: dev.id,
                timestamp,
                host_nanos,
                code: PadCode((u32::from(USAGE_PAGE_BUTTON) << 16) | u32::from(pa)),
                uuid: dev.uuid,
                value: 0.0,
                pressed: false,
            });
            a += 1;
        } else {
            (emit_pad)(PadEvent::RawButton {
                id: dev.id,
                timestamp,
                host_nanos,
                code: PadCode((u32::from(USAGE_PAGE_BUTTON) << 16) | u32::from(nb)),
                uuid: dev.uuid,
                value: 1.0,
                pressed: true,
            });
            b += 1;
        }
    }
    while a < prev.len() {
        let u = prev[a];
        (emit_pad)(PadEvent::RawButton {
            id: dev.id,
            timestamp,
            host_nanos,
            code: PadCode((u32::from(USAGE_PAGE_BUTTON) << 16) | u32::from(u)),
            uuid: dev.uuid,
            value: 0.0,
            pressed: false,
        });
        a += 1;
    }
    while b < now.len() {
        let u = now[b];
        (emit_pad)(PadEvent::RawButton {
            id: dev.id,
            timestamp,
            host_nanos,
            code: PadCode((u32::from(USAGE_PAGE_BUTTON) << 16) | u32::from(u)),
            uuid: dev.uuid,
            value: 1.0,
            pressed: true,
        });
        b += 1;
    }
}

fn process_hid_report<F>(
    emit_pad: &mut F,
    dev: &mut Dev,
    timestamp: Instant,
    host_nanos: u64,
    report: &mut [u8],
) -> bool
where
    F: FnMut(PadEvent),
{
    if dev.max_buttons == 0 || dev.preparsed.is_empty() {
        return false;
    }

    let mut len = dev.max_buttons;
    // SAFETY: `dev.preparsed` is the live preparsed-data blob for this HID, the
    // report is borrowed for the duration of the call, and the initialized
    // `buttons_now` buffer has exactly `max_buttons` writable entries.
    let status = unsafe {
        HidP_GetUsages(
            HidP_Input,
            USAGE_PAGE_BUTTON,
            0,
            dev.buttons_now.as_mut_ptr(),
            &raw mut len,
            dev.preparsed.as_ptr() as isize,
            report.as_mut_ptr(),
            report.len() as u32,
        )
    };
    if status != HIDP_STATUS_SUCCESS {
        return false;
    }

    let now_len = len as usize;
    if now_len > dev.buttons_now.len() {
        return false;
    }
    dev.buttons_now[..now_len].sort_unstable();

    emit_button_diff(
        emit_pad,
        dev,
        timestamp,
        host_nanos,
        &dev.buttons_now[..now_len],
    );
    std::mem::swap(&mut dev.buttons_prev, &mut dev.buttons_now);
    dev.buttons_prev_len = now_len;

    let mut hat: u32 = 0;
    // SAFETY: `dev.preparsed` is the live preparsed-data blob for this HID, and
    // `hat` is a writable stack local for the requested usage value.
    let status = unsafe {
        HidP_GetUsageValue(
            HidP_Input,
            USAGE_PAGE_GENERIC,
            0,
            USAGE_HAT_SWITCH,
            &raw mut hat,
            dev.preparsed.as_ptr() as isize,
            report.as_ptr(),
            report.len() as u32,
        )
    };
    if status == HIDP_STATUS_USAGE_NOT_FOUND {
        return true;
    }
    if status != HIDP_STATUS_SUCCESS {
        return false;
    }

    let hat = hat as i32;
    let mut hat0: i32 = -1;
    if hat >= dev.hat_min && hat <= dev.hat_max {
        let span = dev.hat_max - dev.hat_min + 1;
        let idx = hat - dev.hat_min;
        if span == 8 || (span == 9 && dev.hat_min == 0 && idx < 8) {
            hat0 = idx;
        } else if span == 4 {
            hat0 = idx * 2;
        }
    }

    let want_up = matches!(hat0, 0 | 1 | 7);
    let want_right = matches!(hat0, 1..=3);
    let want_down = matches!(hat0, 3..=5);
    let want_left = matches!(hat0, 5..=7);
    emit_dir_edges(
        emit_pad,
        dev.id,
        &mut dev.dir,
        timestamp,
        host_nanos,
        [want_up, want_down, want_left, want_right],
    );
    true
}

#[inline(always)]
fn handle_keyboard_input(ctx: &mut Ctx, size_bytes: usize) {
    if !WINDOW_FOCUSED.load(Ordering::Relaxed) {
        return;
    }
    if size_bytes < size_of::<RAWINPUTHEADER>() + size_of::<RAWKEYBOARD>() {
        return;
    }

    // SAFETY: the size check above guarantees `ctx.buf` contains at least a raw
    // input header plus one `RAWKEYBOARD`, so the unaligned read from the payload
    // is within bounds for this message.
    unsafe {
        let keyboard = ptr::read_unaligned(
            ctx.buf
                .as_ptr()
                .add(size_of::<RAWINPUTHEADER>())
                .cast::<RAWKEYBOARD>(),
        );
        let pressed = matches!(keyboard.Message, WM_KEYDOWN | WM_SYSKEYDOWN);
        let released = matches!(keyboard.Message, WM_KEYUP | WM_SYSKEYUP);
        if !pressed && !released {
            return;
        }

        let Some((code, slot)) = raw_keyboard_code(keyboard) else {
            return;
        };

        let repeat = pressed && ctx.held[slot];
        ctx.held[slot] = pressed;

        let (timestamp, host_nanos) = ctx.host.sample_time();
        (ctx.emit_key)(RawKeyboardEvent {
            code,
            pressed,
            repeat,
            timestamp,
            host_nanos,
        });
    }
}

#[inline]
fn read_raw_input(
    buf: &mut Vec<u8>,
    mut get_data: impl FnMut(Option<&mut [u8]>, &mut u32) -> u32,
) -> Option<usize> {
    let mut size = u32::try_from(buf.len()).ok()?;
    let mut copied = if buf.is_empty() {
        u32::MAX
    } else {
        get_data(Some(buf), &mut size)
    };
    if copied == u32::MAX {
        // Query only on the first read or when the retained buffer cannot be used.
        size = 0;
        if get_data(None, &mut size) == u32::MAX || size == 0 {
            return None;
        }
        buf.resize(buf.len().max(size as usize), 0);
        copied = get_data(Some(&mut buf[..size as usize]), &mut size);
    }
    // The return value is the copied length; pcbSize may still be the capacity.
    if copied == u32::MAX || !(size_of::<RAWINPUTHEADER>()..=buf.len()).contains(&(copied as usize))
    {
        return None;
    }
    Some(copied as usize)
}

fn handle_wm_input(ctx: &mut Ctx, hraw: HRAWINPUT) {
    let Some(size_bytes) = read_raw_input(&mut ctx.buf, |data, size| {
        // SAFETY: the optional slice is live writable storage for the supplied
        // byte count; None asks Windows for the required buffer size.
        unsafe {
            GetRawInputData(
                hraw,
                RID_INPUT,
                data.map_or(ptr::null_mut(), |buf| buf.as_mut_ptr().cast::<c_void>()),
                size,
                size_of::<RAWINPUTHEADER>() as u32,
            )
        }
    }) else {
        return;
    };
    // SAFETY: read_raw_input checked the copied header length. Each payload
    // parser is bounded by that copied length, not the retained buffer's length.
    unsafe {
        let header: RAWINPUTHEADER = ptr::read_unaligned(ctx.buf.as_ptr().cast::<RAWINPUTHEADER>());
        if header.dwType == RIM_TYPEKEYBOARD {
            handle_keyboard_input(ctx, size_bytes);
            return;
        }
        if header.dwType != RIM_TYPEHID || !ctx.enable_pad {
            return;
        }

        let dev_handle = header.hDevice;
        let dev_key = hkey(dev_handle);
        {
            let host = ctx.host;
            let (emit_pad, buf, devices) = (&mut ctx.emit_pad, &mut ctx.buf, &mut ctx.devices);
            if let Some(dev) = devices.get_mut(&dev_key) {
                process_hid_reports(emit_pad, dev, buf, size_bytes, host, None);
                return;
            }
        }

        // Preserve the original first-report timestamp across device discovery,
        // which may query several Win32/HID properties before the device exists
        // in `ctx.devices`.
        let (timestamp, host_nanos) = ctx.host.sample_time();
        add_device(ctx, dev_handle, false);
        let host = ctx.host;
        let (emit_pad, buf, devices) = (&mut ctx.emit_pad, &mut ctx.buf, &mut ctx.devices);
        let Some(dev) = devices.get_mut(&dev_key) else {
            return;
        };
        process_hid_reports(
            emit_pad,
            dev,
            buf,
            size_bytes,
            host,
            Some((timestamp, host_nanos)),
        );
    }
}

// SAFETY: Windows invokes this window procedure with the ABI and userdata contract established by
// `CreateWindowExW`; `GWLP_USERDATA` is either null or the boxed `Ctx` pointer stored in WM_CREATE.
unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    // SAFETY: `GWLP_USERDATA` stores either null or the `Ctx` pointer we place in
    // `WM_CREATE`. We only dereference it after null checks below.
    let ctx_ptr = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) } as *mut Ctx;
    match msg {
        WM_CREATE => {
            let cs = lparam as *const CREATESTRUCTW;
            if !cs.is_null() {
                // SAFETY: `cs` comes directly from `WM_CREATE`, so reading its
                // `lpCreateParams` field is valid for this call frame.
                let p = unsafe { (*cs).lpCreateParams }.cast::<Ctx>();
                // SAFETY: `p` is the boxed context pointer passed to
                // `CreateWindowExW`, and storing it in `GWLP_USERDATA` is how the
                // window procedure recovers that context on later messages.
                unsafe { SetWindowLongPtrW(hwnd, GWLP_USERDATA, p as _) };
            }
            0
        }
        WM_INPUT => {
            if !ctx_ptr.is_null() {
                // SAFETY: `ctx_ptr` was checked for null and points to the live
                // boxed `Ctx` for this window. `lparam` carries the raw-input handle
                // for the current message.
                unsafe { handle_wm_input(&mut *ctx_ptr, lparam as HRAWINPUT) };
            }
            0
        }
        WM_INPUT_DEVICE_CHANGE => {
            if !ctx_ptr.is_null() {
                // SAFETY: `ctx_ptr` was checked for null and points to the live
                // boxed `Ctx` for this window.
                let ctx = unsafe { &mut *ctx_ptr };
                if ctx.enable_pad {
                    let h = lparam as HANDLE;
                    match wparam {
                        GIDC_ARRIVAL_U32 => add_device(ctx, h, false),
                        GIDC_REMOVAL_U32 => remove_device(ctx, h),
                        _ => {}
                    }
                }
            }
            0
        }
        WM_DESTROY => {
            // SAFETY: posting quit is side-effect-only and takes no borrowed Rust
            // memory.
            unsafe { PostQuitMessage(0) };
            0
        }
        // SAFETY: forwarding all unhandled messages to `DefWindowProcW` is the
        // required default Win32 behavior for this window procedure.
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}

fn run_inner(mut ctx: Box<Ctx>) {
    let _thread_policy = ctx.host.boost_input_thread();
    // SAFETY: this thread owns the Win32 class registration, message-only window,
    // and message loop. The boxed `ctx` pointer is passed to `CreateWindowExW` and
    // intentionally leaked at shutdown so `GWLP_USERDATA` never dangles while the
    // window can still receive messages.
    unsafe {
        let class_name: Vec<u16> = "deadlib_raw_input\0".encode_utf16().collect();
        let hinst = GetModuleHandleW(ptr::null());
        if hinst.is_null() {
            disable_backend(
                &mut ctx,
                "module handle lookup",
                std::io::Error::last_os_error(),
            );
            return;
        }

        let wc = WNDCLASSEXW {
            cbSize: size_of::<WNDCLASSEXW>() as u32,
            lpfnWndProc: Some(wndproc),
            hInstance: hinst,
            lpszClassName: class_name.as_ptr(),
            ..Default::default()
        };
        RegisterClassExW(&raw const wc);

        let hwnd = CreateWindowExW(
            0,
            wc.lpszClassName,
            ptr::null(),
            0,
            0,
            0,
            0,
            0,
            HWND_MESSAGE,
            ptr::null_mut(),
            hinst,
            ptr::addr_of_mut!(*ctx).cast::<c_void>().cast_const(),
        );
        if hwnd.is_null() {
            disable_backend(&mut ctx, "window creation", std::io::Error::last_os_error());
            return;
        }

        RAW_INPUT_HWND.store(hwnd as isize, Ordering::Release);
        REGISTERED_KEYBOARD_CAPTURE.store(KEYBOARD_CAPTURE_UNKNOWN, Ordering::Release);
        let _ = sync_keyboard_registration(hwnd);

        if ctx.enable_pad {
            if register_controllers(hwnd) {
                enumerate_existing(&mut ctx);
            }
            emit_startup_complete(&mut ctx);
        }

        let mut msg = MSG::default();
        loop {
            let ok = GetMessageW(&raw mut msg, ptr::null_mut(), 0, 0);
            if ok <= 0 {
                break;
            }
            if msg.message != WM_INPUT {
                let _ = TranslateMessage(&raw const msg);
            }
            DispatchMessageW(&raw const msg);
        }

        RAW_INPUT_HWND.store(0, Ordering::Release);
        REGISTERED_KEYBOARD_CAPTURE.store(KEYBOARD_CAPTURE_UNKNOWN, Ordering::Release);
        std::mem::forget(ctx);
    }
}

pub fn run(
    emit_pad: impl FnMut(PadEvent) + Send + 'static,
    emit_sys: impl FnMut(GpSystemEvent) + Send + 'static,
    emit_key: impl FnMut(RawKeyboardEvent) + Send + 'static,
    host: BackendHost,
) {
    run_inner(Box::new(Ctx {
        host,
        emit_pad: Box::new(emit_pad),
        emit_sys: Box::new(emit_sys),
        emit_key: Box::new(emit_key),
        devices: FxHashMap::default(),
        id_by_uuid: HashMap::new(),
        refs_by_uuid: HashMap::new(),
        buf: Vec::with_capacity(1024),
        held: [false; RAW_KEY_HELD_SLOTS],
        enable_pad: true,
    }));
}

#[cfg(not(target_vendor = "win7"))]
pub fn run_keyboard_only(
    emit_key: impl FnMut(RawKeyboardEvent) + Send + 'static,
    host: BackendHost,
) {
    run_inner(Box::new(Ctx {
        host,
        emit_pad: Box::new(|_| {}),
        emit_sys: Box::new(|_| {}),
        emit_key: Box::new(emit_key),
        devices: FxHashMap::default(),
        id_by_uuid: HashMap::new(),
        refs_by_uuid: HashMap::new(),
        buf: Vec::with_capacity(1024),
        held: [false; RAW_KEY_HELD_SLOTS],
        enable_pad: false,
    }));
}

#[cfg(test)]
mod tests {
    use super::{
        KEYBOARD_CAPTURE_DISABLED, KEYBOARD_CAPTURE_ENABLED, KEYBOARD_CAPTURE_UNKNOWN,
        RAWINPUTHEADER, hid_report_payload, keyboard_capture_sync_needed, rawinput_uuid,
        read_raw_input, remember_report, report_is_duplicate,
    };
    use std::mem::size_of;

    #[test]
    fn keyboard_mapping_preserves_extended_keys_and_raw_input_filters() {
        use super::{
            KeyCode, RAWKEYBOARD, RI_KEY_E0, RI_KEY_E1, VK_NUMLOCK, VK_SHIFT, raw_keyboard_code,
        };

        let raw = |make_code, flags: u32, vkey| RAWKEYBOARD {
            MakeCode: make_code,
            Flags: flags as u16,
            VKey: vkey,
            ..Default::default()
        };
        for (make, flags, vkey, expected) in [
            (0x4b, 0, 0x64, (KeyCode::Numpad4, 0x4b)),
            (0x4b, RI_KEY_E0, 0x25, (KeyCode::ArrowLeft, 0x14b)),
            (0x45, 0, VK_NUMLOCK, (KeyCode::NumLock, 0x45)),
            (0x45, RI_KEY_E0, VK_NUMLOCK, (KeyCode::NumLock, 0x45)),
            (0x45, 0, 0x13, (KeyCode::Pause, 0x45)),
        ] {
            assert_eq!(raw_keyboard_code(raw(make, flags, vkey)), Some(expected));
        }
        assert_eq!(raw_keyboard_code(raw(0x1d, RI_KEY_E1, 0x13)), None);
        assert_eq!(raw_keyboard_code(raw(0x2a, RI_KEY_E0, VK_SHIFT)), None);
        assert_eq!(raw_keyboard_code(raw(0x4b, 0, VK_SHIFT)), None);
    }

    fn hid_message(report_size: u32, report_count: u32, payload: &[u8]) -> Vec<u8> {
        let header_len = size_of::<RAWINPUTHEADER>();
        let mut message = vec![0; header_len + 8 + payload.len()];
        message[header_len..header_len + 4].copy_from_slice(&report_size.to_ne_bytes());
        message[header_len + 4..header_len + 8].copy_from_slice(&report_count.to_ne_bytes());
        message[header_len + 8..].copy_from_slice(payload);
        message
    }

    #[test]
    fn retained_raw_input_buffer_reads_once_and_uses_copied_length() {
        let message = hid_message(3, 2, &[1, 2, 3, 4, 5, 6]);
        let mut buf = vec![0xaa; 1024];
        let ptr = buf.as_ptr();
        let mut calls = 0;
        let copied = read_raw_input(&mut buf, |data, size| {
            calls += 1;
            let data = data.expect("a warm buffer should read directly");
            assert_eq!(*size, 1024);
            data[..message.len()].copy_from_slice(&message);
            // Leave pcbSize unchanged, as it is not the copied-length contract.
            message.len() as u32
        })
        .unwrap();
        assert_eq!(calls, 1);
        assert_eq!(buf.as_ptr(), ptr);
        assert_eq!(copied, message.len());
        assert_eq!(&buf[..copied], message);
        assert_eq!(buf[copied], 0xaa);
        assert_eq!(
            hid_report_payload(&mut buf, copied).unwrap().0,
            [1, 2, 3, 4, 5, 6]
        );
    }

    #[test]
    fn raw_input_queries_and_retries_only_when_needed() {
        let message = hid_message(5, 2, &[1; 10]);
        for initial_len in [0, size_of::<RAWINPUTHEADER>()] {
            let mut buf = vec![0; initial_len];
            let mut calls = Vec::new();
            let copied = read_raw_input(&mut buf, |data, size| {
                calls.push(data.is_some());
                let Some(data) = data else {
                    *size = message.len() as u32;
                    return 0;
                };
                if data.len() < message.len() {
                    return u32::MAX;
                }
                data[..message.len()].copy_from_slice(&message);
                message.len() as u32
            })
            .unwrap();
            assert_eq!(copied, message.len());
            assert_eq!(buf, message);
            assert_eq!(
                calls,
                if initial_len == 0 {
                    vec![false, true]
                } else {
                    vec![true, false, true]
                }
            );
        }
    }

    #[test]
    fn raw_input_rejects_failed_and_short_reads_without_using_stale_bytes() {
        let mut buf = vec![0xaa; 128];
        for copied in [0, size_of::<RAWINPUTHEADER>() as u32 - 1, 129] {
            assert!(read_raw_input(&mut buf, |_, _| copied).is_none());
        }
        let mut calls = 0;
        assert!(
            read_raw_input(&mut buf, |_, _| {
                calls += 1;
                u32::MAX
            })
            .is_none()
        );
        assert_eq!(calls, 2);
        let mut calls = 0;
        assert!(
            read_raw_input(&mut buf, |data, size| {
                calls += 1;
                if data.is_none() {
                    *size = 256;
                    0
                } else {
                    u32::MAX
                }
            })
            .is_none()
        );
        assert_eq!(calls, 3);
    }

    #[test]
    fn hid_payload_splits_complete_reports() {
        let mut message = hid_message(3, 2, &[1, 2, 3, 4, 5, 6, 99]);
        let message_len = message.len();
        let (payload, report_size) = hid_report_payload(&mut message, message_len).unwrap();
        assert_eq!(payload, [1, 2, 3, 4, 5, 6]);
        assert_eq!(payload.chunks_exact(report_size).len(), 2);
    }

    #[test]
    fn capture_sync_skips_only_a_confirmed_matching_registration() {
        assert!(!keyboard_capture_sync_needed(
            false,
            KEYBOARD_CAPTURE_DISABLED,
            false,
        ));
        assert!(!keyboard_capture_sync_needed(
            true,
            KEYBOARD_CAPTURE_ENABLED,
            true,
        ));
        assert!(keyboard_capture_sync_needed(
            false,
            KEYBOARD_CAPTURE_UNKNOWN,
            false,
        ));
        assert!(keyboard_capture_sync_needed(
            false,
            KEYBOARD_CAPTURE_DISABLED,
            true,
        ));
    }

    #[test]
    fn duplicate_cache_skips_only_consecutive_reports() {
        let mut last_report = Vec::with_capacity(3);
        let a = [1, 2, 3];
        let b = [4, 5, 6];

        let mut accepted = Vec::new();
        for report in [a, a, b, b, a] {
            if report_is_duplicate(&last_report, &report) {
                continue;
            }
            accepted.push(report);
            remember_report(&mut last_report, &report);
        }

        assert_eq!(accepted, vec![a, b, a]);
        assert!(report_is_duplicate(&last_report, &a));
        last_report.clear();
        assert!(!report_is_duplicate(&last_report, &a));
    }

    #[test]
    fn hid_payload_rejects_invalid_bounds() {
        let header_len = size_of::<RAWINPUTHEADER>();
        let mut message = hid_message(3, 2, &[1, 2, 3, 4, 5, 6]);
        let message_len = message.len();
        assert!(hid_report_payload(&mut message, message_len - 1).is_none());
        assert!(hid_report_payload(&mut message, message_len + 1).is_none());
        assert!(hid_report_payload(&mut message, header_len + 7).is_none());

        let mut empty_reports = hid_message(0, 2, &[]);
        let message_len = empty_reports.len();
        assert!(hid_report_payload(&mut empty_reports, message_len).is_none());
    }

    // A pad that reports a serial keeps the same uuid no matter which port
    // (interface path / RIDI_DEVICENAME) it comes back on. This is the whole
    // point of reading the serial: PadId stays stable across re-plugging.
    #[test]
    fn serial_uuid_is_port_independent() {
        let a = rawinput_uuid(
            0x1234,
            0x5678,
            Some("ABC123"),
            r"\\?\HID#VID_1234&PID_5678&MI_00#7&port_a#{guid}",
        );
        let b = rawinput_uuid(
            0x1234,
            0x5678,
            Some("ABC123"),
            r"\\?\HID#VID_1234&PID_5678&MI_00#9&port_b#{guid}",
        );
        assert_eq!(
            a, b,
            "same serial must yield the same uuid regardless of port path"
        );
    }

    // Distinct serials on the same model are distinct pads.
    #[test]
    fn distinct_serials_are_distinct() {
        let a = rawinput_uuid(0x1234, 0x5678, Some("ABC123"), "name");
        let b = rawinput_uuid(0x1234, 0x5678, Some("ZZZ999"), "name");
        assert_ne!(a, b);
    }

    // Same serial string but different vendor/product is a different device.
    #[test]
    fn vid_pid_participate_in_serial_uuid() {
        let a = rawinput_uuid(0x1234, 0x5678, Some("ABC123"), "name");
        let b = rawinput_uuid(0x1111, 0x5678, Some("ABC123"), "name");
        let c = rawinput_uuid(0x1234, 0x9999, Some("ABC123"), "name");
        assert_ne!(a, b);
        assert_ne!(a, c);
    }

    // Serial-less devices fall back to the interface path, so the uuid follows
    // the port (stable across relaunch on the same port, not across re-plug).
    #[test]
    fn serial_less_falls_back_to_name() {
        let path = r"\\?\HID#VID_1234&PID_5678&MI_00#7&port_a#{guid}";
        let fallback = rawinput_uuid(0x1234, 0x5678, None, path);
        // Deterministic for the same path...
        assert_eq!(fallback, rawinput_uuid(0x1234, 0x5678, None, path));
        // ...and differs from the serial-derived identity for the same device.
        let with_serial = rawinput_uuid(0x1234, 0x5678, Some("ABC123"), path);
        assert_ne!(fallback, with_serial);
        // A different port path yields a different fallback uuid (the old bug).
        let other_port = r"\\?\HID#VID_1234&PID_5678&MI_00#9&port_b#{guid}";
        assert_ne!(fallback, rawinput_uuid(0x1234, 0x5678, None, other_port));
    }
}
