#![allow(non_snake_case)]
use std::ffi::{c_char, c_void};
pub(super) type Ref = *mut c_void;
#[repr(C)]
pub struct Range(pub isize, pub isize);
pub type Report = unsafe extern "C" fn(Ref, i32, Ref, u32, u32, *mut u8, isize);
pub type Removal = unsafe extern "C" fn(Ref, i32, Ref);
#[link(name = "CoreFoundation", kind = "framework")]
unsafe extern "C" {
    pub fn CFRelease(obj: Ref);
    pub fn CFRetain(obj: Ref) -> Ref;
    pub fn CFGetTypeID(obj: Ref) -> usize;
    pub fn CFNumberGetTypeID() -> usize;
    pub fn CFNumberGetValue(n: Ref, kind: i32, out: *mut i32) -> u8;
    pub fn CFStringGetTypeID() -> usize;
    pub fn CFStringCreateWithCString(alloc: Ref, key: *const c_char, encoding: u32) -> Ref;
    pub fn CFStringGetLength(s: Ref) -> isize;
    pub fn CFStringGetCharacters(s: Ref, range: Range, out: *mut u16);
    pub fn CFArrayGetTypeID() -> usize;
    pub fn CFArrayGetCount(a: Ref) -> isize;
    pub fn CFArrayGetValueAtIndex(a: Ref, index: isize) -> Ref;
    pub fn CFDictionaryGetTypeID() -> usize;
    pub fn CFDictionaryGetValue(d: Ref, key: Ref) -> Ref;
    pub fn CFSetGetCount(set: Ref) -> isize;
    pub fn CFSetGetValues(set: Ref, out: *mut Ref);
    pub fn CFDataGetTypeID() -> usize;
    pub fn CFDataGetLength(data: Ref) -> isize;
    pub fn CFDataGetBytes(data: Ref, range: Range, out: *mut u8);
    pub static kCFRunLoopDefaultMode: Ref;
    pub fn CFRunLoopGetCurrent() -> Ref;
    pub fn CFRunLoopRunInMode(mode: Ref, seconds: f64, once: u8) -> i32;
    pub fn CFRunLoopStop(runloop: Ref);
}
#[link(name = "IOKit", kind = "framework")]
unsafe extern "C" {
    pub fn IOHIDManagerCreate(alloc: Ref, options: u32) -> Ref;
    pub fn IOHIDManagerSetDeviceMatching(manager: Ref, matching: Ref);
    pub fn IOHIDManagerCopyDevices(manager: Ref) -> Ref;
    pub fn IOHIDDeviceGetService(device: Ref) -> u32;
    pub fn IOHIDDeviceGetProperty(device: Ref, key: Ref) -> Ref;
    pub fn IORegistryEntryGetRegistryEntryID(service: u32, id: *mut u64) -> i32;
    pub fn IORegistryEntryGetParentEntry(service: u32, plane: *const c_char, out: *mut u32) -> i32;
    pub fn IORegistryEntryCreateCFProperty(service: u32, key: Ref, alloc: Ref, options: u32)
    -> Ref;
    pub fn IORegistryEntryIDMatching(id: u64) -> Ref;
    pub fn IORegistryEntryFromPath(port: u32, path: *const c_char) -> u32;
    pub fn IOServiceGetMatchingService(port: u32, matching: Ref) -> u32;
    pub fn IOObjectRelease(service: u32) -> i32;
    pub fn IOHIDDeviceCreate(alloc: Ref, service: u32) -> Ref;
    pub fn IOHIDDeviceOpen(device: Ref, opts: u32) -> i32;
    pub fn IOHIDDeviceClose(device: Ref, opts: u32) -> i32;
    pub fn IOHIDDeviceScheduleWithRunLoop(device: Ref, loop_ref: Ref, mode: Ref);
    pub fn IOHIDDeviceUnscheduleFromRunLoop(device: Ref, loop_ref: Ref, mode: Ref);
    pub fn IOHIDDeviceRegisterInputReportCallback(
        device: Ref,
        data: *mut u8,
        len: isize,
        callback: Option<Report>,
        ctx: Ref,
    );
    pub fn IOHIDDeviceRegisterRemovalCallback(device: Ref, callback: Option<Removal>, ctx: Ref);
    pub fn IOHIDDeviceSetReport(
        device: Ref,
        kind: u32,
        id: isize,
        data: *const u8,
        len: isize,
    ) -> i32;
    pub fn IOHIDDeviceGetReport(
        device: Ref,
        kind: u32,
        id: isize,
        data: *mut u8,
        len: *mut isize,
    ) -> i32;
    pub fn mach_error_string(status: i32) -> *const c_char;
}
