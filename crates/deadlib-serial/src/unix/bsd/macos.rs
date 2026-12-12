use crate::{SerialPortInfo, SerialPortType, UsbPortInfo};
use std::ffi::{CStr, c_char, c_void};
use std::io;
use std::ptr::null;

type Ref = *const c_void;
const UTF8: u32 = 0x0800_0100;

#[link(name = "IOKit", kind = "framework")]
unsafe extern "C" {
    fn IOServiceMatching(class: *const c_char) -> *mut c_void;
    fn IOServiceGetMatchingServices(port: u32, matching: *mut c_void, iterator: *mut u32) -> i32;
    fn IOIteratorNext(iterator: u32) -> u32;
    fn IOObjectRelease(object: u32) -> i32;
    fn IOObjectGetClass(object: u32, name: *mut c_char) -> i32;
    fn IORegistryEntryGetParentEntry(entry: u32, plane: *const c_char, parent: *mut u32) -> i32;
    fn IORegistryEntryCreateCFProperty(entry: u32, key: Ref, allocator: Ref, options: u32) -> Ref;
}

#[link(name = "CoreFoundation", kind = "framework")]
unsafe extern "C" {
    fn CFRelease(value: Ref);
    fn CFGetTypeID(value: Ref) -> usize;
    fn CFDictionarySetValue(dict: *mut c_void, key: Ref, value: Ref);
    fn CFNumberGetTypeID() -> usize;
    fn CFNumberGetValue(value: Ref, kind: isize, out: *mut i64) -> u8;
    fn CFStringGetTypeID() -> usize;
    fn CFStringCreateWithCString(allocator: Ref, bytes: *const c_char, encoding: u32) -> Ref;
    fn CFStringGetLength(value: Ref) -> isize;
    fn CFStringGetMaximumSizeForEncoding(length: isize, encoding: u32) -> isize;
    fn CFStringGetCString(value: Ref, bytes: *mut c_char, size: isize, encoding: u32) -> u8;
}

// Each wrapper owns one reference returned by an IOKit or CF create call.
struct Object(u32);
impl Drop for Object {
    fn drop(&mut self) {
        unsafe {
            IOObjectRelease(self.0);
        }
    }
}

struct Value(Ref);
impl Drop for Value {
    fn drop(&mut self) {
        unsafe {
            CFRelease(self.0);
        }
    }
}
impl Value {
    fn key(name: &CStr) -> Option<Self> {
        let value = unsafe { CFStringCreateWithCString(null(), name.as_ptr(), UTF8) };
        (!value.is_null()).then(|| Self(value))
    }
    fn string(&self) -> Option<String> {
        // SAFETY: check the dynamic type before using any CFString functions.
        // On success the buffer includes a terminating NUL.
        unsafe {
            if CFGetTypeID(self.0) != CFStringGetTypeID() {
                return None;
            }
            let n = CFStringGetMaximumSizeForEncoding(CFStringGetLength(self.0), UTF8);
            let capacity = usize::try_from(n).ok()?.checked_add(1)?;
            let mut bytes = vec![0u8; capacity];
            if CFStringGetCString(self.0, bytes.as_mut_ptr().cast(), capacity as isize, UTF8) == 0 {
                return None;
            }
            bytes.truncate(bytes.iter().position(|&b| b == 0)?);
            String::from_utf8(bytes).ok()
        }
    }
}

impl Object {
    fn property(&self, name: &CStr) -> Option<Value> {
        let key = Value::key(name)?;
        let value = unsafe { IORegistryEntryCreateCFProperty(self.0, key.0, null(), 0) };
        (!value.is_null()).then(|| Value(value))
    }
    fn text(&self, key: &CStr) -> Option<String> {
        self.property(key)?.string()
    }
    fn number(&self, key: &CStr) -> Option<u16> {
        let value = self.property(key)?;
        let mut out = 0i64;
        // SAFETY: kCFNumberSInt64Type writes a signed 64-bit integer.
        unsafe {
            if CFGetTypeID(value.0) != CFNumberGetTypeID()
                || CFNumberGetValue(value.0, 4, &mut out) == 0
            {
                return None;
            }
        }
        Some(out as u16)
    }
    fn usb_parent(&self) -> Option<Object> {
        let mut entry = self.0;
        let mut previous = None;
        let mut legacy = None;
        loop {
            let mut parent = 0;
            if unsafe { IORegistryEntryGetParentEntry(entry, c"IOService".as_ptr(), &mut parent) }
                != 0
            {
                return legacy;
            }
            // Keep each parent alive until the next reference has been acquired.
            drop(previous.take());
            let object = Object(parent);
            entry = parent;
            let mut class = [0u8; 128];
            // io_name_t has space for 128 bytes.
            if unsafe { IOObjectGetClass(entry, class.as_mut_ptr().cast()) } == 0 {
                match CStr::from_bytes_until_nul(&class).ok() {
                    Some(name) if name == c"IOUSBHostInterface" => return Some(object),
                    Some(name) if name == c"IOUSBDevice" && legacy.is_none() => {
                        legacy = Some(object);
                        continue;
                    }
                    _ => {}
                }
            }
            previous = Some(object);
        }
    }
    fn kind(&self) -> SerialPortType {
        let Some(usb) = self.usb_parent() else {
            return SerialPortType::Unknown;
        };
        SerialPortType::UsbPort(UsbPortInfo {
            vid: usb.number(c"idVendor").unwrap_or_default(),
            pid: usb.number(c"idProduct").unwrap_or_default(),
            serial_number: usb.text(c"USB Serial Number"),
            manufacturer: usb.text(c"USB Vendor Name"),
            product: usb.text(c"USB Product Name"),
        })
    }
}

pub fn available_ports() -> io::Result<Vec<SerialPortInfo>> {
    let key = Value::key(c"IOSerialBSDClientType").ok_or(io::ErrorKind::OutOfMemory)?;
    let value = Value::key(c"IOSerialStream").ok_or(io::ErrorKind::OutOfMemory)?;
    let mut iter = 0;
    // SAFETY: the matching dictionary is consumed by GetMatchingServices,
    // including on failure. The iterator and its results are separately owned.
    unsafe {
        let dict = IOServiceMatching(c"IOSerialBSDClient".as_ptr());
        if dict.is_null() {
            return Err(io::Error::other(
                "IOServiceMatching returned a NULL dictionary.",
            ));
        }
        CFDictionarySetValue(dict, key.0, value.0);
        let status = IOServiceGetMatchingServices(0, dict, &mut iter);
        if status != 0 {
            return Err(io::Error::other(format!("ERROR: {status}")));
        }
    }
    let iter = Object(iter);
    let mut ports = Vec::new();
    loop {
        let entry = unsafe { IOIteratorNext(iter.0) };
        if entry == 0 {
            break;
        }
        let service = Object(entry);
        let kind = service.kind();
        // Preserve both paths and their order. A repeated serial must still
        // trigger the worker's ambiguous-identity handling.
        for key in [c"IOCalloutDevice", c"IODialinDevice"] {
            let name = key.to_string_lossy();
            let value = service
                .property(key)
                .ok_or_else(|| io::Error::other(format!("Key {name} missing in dict")))?;
            let port_name = value.string().ok_or_else(|| {
                io::Error::other(format!("Failed to get string value for {name}"))
            })?;
            ports.push(SerialPortInfo {
                port_name,
                port_type: kind.clone(),
            });
        }
    }
    Ok(ports)
}
