//! One IOHIDDevice and callback run loop per open, including separate SMX
//! reader and writer handles. Discovery never opens or seizes the devices.
#[path = "macos/ffi.rs"]
mod ffi;
use crate::{
    BusType, DeviceInfo, HidError, HidResult, error,
    reports::{Reports, split_report},
};
use ffi::*;
use std::{
    cell::Cell,
    ffi::{CStr, CString},
    ptr::null_mut,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    thread,
};

const OPTIONS: u32 = (!cfg!(feature = "macos-shared-device")) as u32;

struct Owned(Ref);
impl Drop for Owned {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe { CFRelease(self.0) }
        }
    }
}
fn key(name: &CStr) -> Owned {
    // SAFETY: constant ASCII keys from IOHIDKeys.h. The caller owns the result.
    Owned(unsafe { CFStringCreateWithCString(null_mut(), name.as_ptr(), 0x08000100) })
}
fn number(value: Ref) -> Option<i32> {
    let mut n = 0;
    // SAFETY: property values are borrowed from a live device or dictionary.
    unsafe {
        (!value.is_null()
            && CFGetTypeID(value) == CFNumberGetTypeID()
            && CFNumberGetValue(value, 3, &mut n) != 0)
            .then_some(n)
    }
}
fn property(device: Ref, name: &CStr) -> Ref {
    unsafe { IOHIDDeviceGetProperty(device, key(name).0) }
}
fn string(device: Ref, name: &CStr, limit: usize) -> String {
    let value = property(device, name);
    let mut data = [0; 255];
    // SAFETY: CFString lengths and ranges are measured in UTF-16 code units.
    unsafe {
        if value.is_null() || CFGetTypeID(value) != CFStringGetTypeID() {
            return String::new();
        }
        let n = (CFStringGetLength(value) as usize)
            .min(limit)
            .min(data.len());
        CFStringGetCharacters(value, Range(0, n as isize), data.as_mut_ptr());
        String::from_utf16_lossy(&data[..n])
    }
}
fn interface(device: Ref, service: u32) -> i32 {
    let key = key(c"bInterfaceNumber");
    // SAFETY: the device owns the initial service. Each parent lookup returns
    // an independent reference, released after the next lookup.
    unsafe {
        if let Some(n) = number(IOHIDDeviceGetProperty(device, key.0)) {
            return n;
        }
        let mut current = service;
        let mut owned = false;
        while current != 0 {
            let value = Owned(IORegistryEntryCreateCFProperty(
                current,
                key.0,
                null_mut(),
                0,
            ));
            let result = number(value.0);
            let mut parent = 0;
            let more = result.is_none()
                && IORegistryEntryGetParentEntry(current, c"IOService".as_ptr(), &mut parent) == 0;
            if owned {
                IOObjectRelease(current);
            }
            if !more {
                return result.unwrap_or(-1);
            }
            current = parent;
            owned = true;
        }
    }
    -1
}

pub(super) fn enumerate(devices: &mut Vec<DeviceInfo>) -> HidResult<()> {
    // SAFETY: the copied set retains each device through the entire iteration.
    unsafe {
        let manager = Owned(IOHIDManagerCreate(null_mut(), 0));
        if manager.0.is_null() {
            return Err(error("Failed to create IOHIDManager"));
        }
        IOHIDManagerSetDeviceMatching(manager.0, null_mut());
        let set = Owned(IOHIDManagerCopyDevices(manager.0));
        if set.0.is_null() {
            return Ok(());
        }
        let n = CFSetGetCount(set.0) as usize;
        let mut entries = vec![null_mut(); n];
        CFSetGetValues(set.0, entries.as_mut_ptr());
        devices.reserve(n);
        let page_key = key(c"DeviceUsagePage");
        let usage_key = key(c"DeviceUsage");
        for dev in entries {
            let service = IOHIDDeviceGetService(dev);
            let mut id = 0;
            let path = if service != 0 && IORegistryEntryGetRegistryEntryID(service, &mut id) == 0 {
                format!("DevSrvsID:{id}")
            } else {
                String::new()
            };
            let bus = match string(dev, c"Transport", 32).as_str() {
                "USB" => BusType::Usb,
                s if s.starts_with("Bluetooth") => BusType::Bluetooth,
                "I2C" => BusType::I2c,
                "SPI" => BusType::Spi,
                _ => BusType::Unknown,
            };
            let int = |k| number(property(dev, k)).unwrap_or_default() as u16;
            let usage_page = int(c"PrimaryUsagePage");
            let usage = int(c"PrimaryUsage");
            let first = devices.len();
            devices.push(DeviceInfo {
                path: CString::new(path).unwrap(),
                vendor: int(c"VendorID"),
                product_id: int(c"ProductID"),
                release: int(c"VersionNumber"),
                manufacturer: Some(string(dev, c"Manufacturer", 255)),
                product: Some(string(dev, c"Product", 255)),
                serial: Some(string(dev, c"SerialNumber", 255)),
                usage_page,
                usage,
                bus,
                interface: if bus == BusType::Usb {
                    interface(dev, service)
                } else {
                    -1
                },
            });
            let pairs = property(dev, c"DeviceUsagePairs");
            if pairs.is_null() || CFGetTypeID(pairs) != CFArrayGetTypeID() {
                continue;
            }
            for i in 0..CFArrayGetCount(pairs) {
                let dict = CFArrayGetValueAtIndex(pairs, i);
                if dict.is_null() || CFGetTypeID(dict) != CFDictionaryGetTypeID() {
                    continue;
                }
                let Some(page) = number(CFDictionaryGetValue(dict, page_key.0)) else {
                    continue;
                };
                let Some(id) = number(CFDictionaryGetValue(dict, usage_key.0)) else {
                    continue;
                };
                if (page as u16, id as u16) != (usage_page, usage) {
                    devices.push(DeviceInfo {
                        usage_page: page as u16,
                        usage: id as u16,
                        ..devices[first].clone()
                    });
                }
            }
        }
    }
    Ok(())
}

unsafe extern "C" fn input(ctx: Ref, _: i32, _: Ref, _: u32, _: u32, bytes: *mut u8, len: isize) {
    // SAFETY: registration keeps the context and report buffer live until unscheduling.
    if len >= 0 && !bytes.is_null() {
        unsafe { (&*ctx.cast::<Reports>()).push(std::slice::from_raw_parts(bytes, len as usize)) }
    }
}
unsafe extern "C" fn removal(ctx: Ref, _: i32, _: Ref) {
    unsafe { (&*ctx.cast::<Reports>()).disconnect() }
}

struct OpenDevice(Owned);
// SAFETY: IOKit allows scheduling and synchronous report I/O from different threads.
// The run loop worker holds its own Arc until both callbacks are removed.
unsafe impl Send for OpenDevice {}
unsafe impl Sync for OpenDevice {}
impl OpenDevice {
    fn raw(&self) -> Ref {
        self.0.0
    }
}
impl Drop for OpenDevice {
    fn drop(&mut self) {
        unsafe {
            IOHIDDeviceClose(self.raw(), OPTIONS);
        }
    }
}
struct Worker {
    reports: Reports,
    stop: AtomicBool,
}

pub struct HidDevice {
    device: Arc<OpenDevice>,
    worker: Arc<Worker>,
    run_loop: Owned,
    thread: Option<thread::JoinHandle<()>>,
    blocking: Cell<bool>,
}
// SAFETY: CFRunLoopStop may be called on another thread. Only the worker runs it.
unsafe impl Send for HidDevice {}
impl Drop for HidDevice {
    fn drop(&mut self) {
        self.worker.stop.store(true, Ordering::Release);
        unsafe { CFRunLoopStop(self.run_loop.0) };
        if let Some(handle) = self.thread.take() {
            let _ = handle.join();
        }
    }
}

fn run(device: Arc<OpenDevice>, worker: Arc<Worker>, len: usize, ready: mpsc::SyncSender<usize>) {
    let mut data = vec![0u8; len];
    let ctx = std::ptr::from_ref(&worker.reports).cast_mut().cast();
    let raw = device.raw();
    // SAFETY: data and worker stay live until the run loop stops delivering
    // callbacks. Registration and teardown happen on that same worker thread.
    unsafe {
        let run_loop = CFRunLoopGetCurrent();
        IOHIDDeviceRegisterInputReportCallback(
            raw,
            data.as_mut_ptr(),
            len as isize,
            Some(input),
            ctx,
        );
        IOHIDDeviceRegisterRemovalCallback(raw, Some(removal), ctx);
        IOHIDDeviceScheduleWithRunLoop(raw, run_loop, kCFRunLoopDefaultMode);
        if ready.send(CFRetain(run_loop) as usize).is_ok() {
            while !worker.stop.load(Ordering::Acquire) {
                // Bound the stop-before-run race even if no reports arrive.
                if CFRunLoopRunInMode(kCFRunLoopDefaultMode, 0.1, 0) == 1 {
                    break;
                }
            }
        } else {
            CFRelease(run_loop)
        }
        IOHIDDeviceUnscheduleFromRunLoop(raw, run_loop, kCFRunLoopDefaultMode);
        IOHIDDeviceRegisterInputReportCallback(
            raw,
            data.as_mut_ptr(),
            len as isize,
            None,
            null_mut(),
        );
        IOHIDDeviceRegisterRemovalCallback(raw, None, null_mut());
    }
    worker.reports.disconnect();
}

fn check(status: i32, op: &str) -> HidResult<()> {
    if status == 0 {
        return Ok(());
    }
    let msg = unsafe { mach_error_string(status) };
    let msg = if msg.is_null() {
        "unknown error".into()
    } else {
        unsafe { CStr::from_ptr(msg) }.to_string_lossy()
    };
    Err(error(format!("{op}: (0x{status:08X}) {msg}")))
}
impl HidDevice {
    pub(super) fn open(path: &CStr) -> HidResult<Self> {
        // SAFETY: matching consumes the dictionary. IOHIDDeviceCreate returns
        // a retained object independent of the registry entry.
        let device = unsafe {
            let service = if let Some(id) = path.to_bytes().strip_prefix(b"DevSrvsID:") {
                let id = std::str::from_utf8(id)
                    .ok()
                    .and_then(|s| s.parse().ok())
                    .unwrap_or_default();
                let dict = IORegistryEntryIDMatching(id);
                if dict.is_null() {
                    0
                } else {
                    IOServiceGetMatchingService(0, dict)
                }
            } else {
                IORegistryEntryFromPath(0, path.as_ptr())
            };
            if service == 0 {
                return Err(error(
                    "hid_open_path: device mach entry not found with the given path",
                ));
            }
            let dev = Owned(IOHIDDeviceCreate(null_mut(), service));
            IOObjectRelease(service);
            if dev.0.is_null() {
                return Err(error(
                    "hid_open_path: failed to create IOHIDDevice from the mach entry",
                ));
            }
            check(
                IOHIDDeviceOpen(dev.0, OPTIONS),
                "hid_open_path: failed to open IOHIDDevice from mach entry",
            )?;
            Arc::new(OpenDevice(dev))
        };
        let len = number(property(device.raw(), c"MaxInputReportSize"))
            .unwrap_or_default()
            .max(0) as usize;
        if len > 1 << 20 {
            return Err(error("Invalid HID input report size"));
        }
        let worker = Arc::new(Worker {
            reports: Reports::new(len),
            stop: AtomicBool::new(false),
        });
        let (tx, rx) = mpsc::sync_channel(1);
        let d = device.clone();
        let w = worker.clone();
        let thread = thread::Builder::new().spawn(move || run(d, w, len, tx))?;
        let run_loop = Owned(rx.recv().map_err(|_| error("Failed to start HID reader"))? as Ref);
        Ok(Self {
            device,
            worker,
            run_loop,
            thread: Some(thread),
            blocking: Cell::new(true),
        })
    }
    pub fn set_blocking_mode(&self, b: bool) -> HidResult<()> {
        self.blocking.set(b);
        Ok(())
    }
    pub fn read(&self, out: &mut [u8]) -> HidResult<usize> {
        self.read_timeout(out, if self.blocking.get() { -1 } else { 0 })
    }
    pub fn read_timeout(&self, out: &mut [u8], ms: i32) -> HidResult<usize> {
        self.worker.reports.read(out, ms)
    }
    fn set(&self, kind: u32, data: &[u8]) -> HidResult<()> {
        let (id, body) = split_report(data)?;
        if self.worker.reports.disconnected() {
            return Err(error("Device is disconnected"));
        }
        // SAFETY: synchronous report transfer on a retained IOHIDDevice.
        check(
            unsafe {
                IOHIDDeviceSetReport(
                    self.device.raw(),
                    kind,
                    id.into(),
                    body.as_ptr(),
                    body.len() as isize,
                )
            },
            "IOHIDDeviceSetReport failed",
        )
    }
    pub fn write(&self, data: &[u8]) -> HidResult<usize> {
        self.set(1, data)?;
        Ok(data.len())
    }
    pub fn send_feature_report(&self, data: &[u8]) -> HidResult<()> {
        self.set(2, data)
    }
    pub fn get_feature_report(&self, data: &mut [u8]) -> HidResult<usize> {
        let id = *data.first().ok_or(HidError::InvalidZeroSizeData)?;
        if self.worker.reports.disconnected() {
            return Err(error("Device is disconnected"));
        }
        let start = usize::from(id == 0);
        let mut len = (data.len() - start) as isize;
        check(
            unsafe {
                IOHIDDeviceGetReport(
                    self.device.raw(),
                    2,
                    id.into(),
                    data[start..].as_mut_ptr(),
                    &mut len,
                )
            },
            "IOHIDDeviceGetReport failed",
        )?;
        Ok(len as usize + start)
    }
    pub fn get_report_descriptor(&self, out: &mut [u8]) -> HidResult<usize> {
        let desc = property(self.device.raw(), c"ReportDescriptor");
        unsafe {
            if desc.is_null() || CFGetTypeID(desc) != CFDataGetTypeID() {
                return Err(error("Failed to get kIOHIDReportDescriptorKey property"));
            }
            let n = out.len().min(CFDataGetLength(desc) as usize);
            CFDataGetBytes(desc, Range(0, n as isize), out.as_mut_ptr());
            Ok(n)
        }
    }
    pub fn get_manufacturer_string(&self) -> HidResult<Option<String>> {
        Ok(Some(string(self.device.raw(), c"Manufacturer", 127)))
    }
    pub fn get_product_string(&self) -> HidResult<Option<String>> {
        Ok(Some(string(self.device.raw(), c"Product", 127)))
    }
    pub fn get_serial_number_string(&self) -> HidResult<Option<String>> {
        Ok(Some(string(self.device.raw(), c"SerialNumber", 127)))
    }
}
