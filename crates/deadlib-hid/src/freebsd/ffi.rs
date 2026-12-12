//! FreeBSD base system libusb.h. All descriptor pointers belong to the config.
use std::ffi::c_void;
pub type Ptr = *mut c_void;
#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct Descriptor {
    prefix: [u8; 8],
    pub vendor: u16,
    pub product: u16,
    pub release: u16,
    pub manufacturer: u8,
    pub name: u8,
    pub serial: u8,
    configs: u8,
}
#[repr(C)]
pub struct Config {
    prefix: [u8; 4],
    pub count: u8,
    pub value: u8,
    attrs: [u8; 3],
    pub interfaces: *const Interface,
    extra: *const u8,
    len: i32,
}
#[repr(C)]
pub struct Interface {
    pub settings: *const Setting,
    pub count: i32,
}
#[repr(C)]
pub struct Setting {
    header: [u8; 2],
    pub number: u8,
    pub alt: u8,
    pub count: u8,
    pub class: u8,
    pub subclass: u8,
    pub protocol: u8,
    name: u8,
    pub endpoints: *const Endpoint,
    pub extra: *const u8,
    pub len: i32,
}
#[repr(C)]
pub struct Endpoint {
    header: [u8; 2],
    pub address: u8,
    pub attrs: u8,
    pub packet: u16,
    interval: [u8; 3],
    extra: *const u8,
    len: i32,
}
#[repr(C)]
pub struct Transfer {
    pub handle: Ptr,
    pub flags: u8,
    pub endpoint: u8,
    pub kind: u8,
    pub timeout: u32,
    pub status: i32,
    pub length: i32,
    pub actual: i32,
    pub callback: Option<unsafe extern "C" fn(*mut Transfer)>,
    pub user_data: Ptr,
    pub buffer: *mut u8,
    pub packets: i32,
}
#[repr(C)]
pub struct Timeval(pub i64, pub i64);

#[link(name = "usb")]
unsafe extern "C" {
    pub fn libusb_init(ctx: *mut Ptr) -> i32;
    pub fn libusb_exit(ctx: Ptr);
    pub fn libusb_get_device_list(ctx: Ptr, list: *mut *mut Ptr) -> isize;
    pub fn libusb_free_device_list(list: *mut Ptr, unref: i32);
    pub fn libusb_get_device_descriptor(dev: Ptr, desc: *mut Descriptor) -> i32;
    pub fn libusb_get_active_config_descriptor(dev: Ptr, conf: *mut *mut Config) -> i32;
    pub fn libusb_get_config_descriptor(dev: Ptr, n: u8, conf: *mut *mut Config) -> i32;
    pub fn libusb_free_config_descriptor(conf: *mut Config);
    pub fn libusb_get_bus_number(dev: Ptr) -> u8;
    pub fn libusb_get_port_numbers(dev: Ptr, out: *mut u8, n: u8) -> i32;
    pub fn libusb_open(dev: Ptr, handle: *mut Ptr) -> i32;
    pub fn libusb_close(handle: Ptr);
    pub fn libusb_claim_interface(handle: Ptr, n: i32) -> i32;
    pub fn libusb_release_interface(handle: Ptr, n: i32) -> i32;
    pub fn libusb_set_interface_alt_setting(handle: Ptr, n: i32, alt: i32) -> i32;
    pub fn libusb_get_string_descriptor(
        handle: Ptr,
        index: u8,
        lang: u16,
        data: *mut u8,
        len: i32,
    ) -> i32;
    pub fn libusb_control_transfer(
        handle: Ptr,
        kind: u8,
        request: u8,
        value: u16,
        index: u16,
        data: *mut u8,
        len: u16,
        ms: u32,
    ) -> i32;
    pub fn libusb_interrupt_transfer(
        handle: Ptr,
        endpoint: u8,
        data: *mut u8,
        len: i32,
        actual: *mut i32,
        ms: u32,
    ) -> i32;
    pub fn libusb_alloc_transfer(packets: i32) -> *mut Transfer;
    pub fn libusb_free_transfer(transfer: *mut Transfer);
    pub fn libusb_submit_transfer(transfer: *mut Transfer) -> i32;
    pub fn libusb_cancel_transfer(transfer: *mut Transfer) -> i32;
    pub fn libusb_handle_events_timeout(ctx: Ptr, tv: *mut Timeval) -> i32;
}
