//! Win7-compatible declarations from hidpi.h, hidsdi.h, cfgmgr32.h and winbase.h.
#![allow(
    non_camel_case_types,
    non_snake_case,
    non_upper_case_globals,
    clippy::upper_case_acronyms
)]
use std::ffi::c_void;
pub type HANDLE = *mut c_void;
pub type BOOL = i32;
pub type PHIDP_PREPARSED_DATA = isize;
pub const INVALID_HANDLE_VALUE: HANDLE = -1isize as HANDLE;
pub const GENERIC_READ: u32 = 0x80000000;
pub const GENERIC_WRITE: u32 = 0x40000000;
pub const FILE_FLAG_OVERLAPPED: u32 = 0x40000000;
pub const FILE_SHARE_READ: u32 = 1;
pub const FILE_SHARE_WRITE: u32 = 2;
pub const OPEN_EXISTING: u32 = 3;
pub const ERROR_IO_INCOMPLETE: u32 = 996;
pub const ERROR_IO_PENDING: u32 = 997;
pub const WAIT_OBJECT_0: u32 = 0;
pub const WAIT_TIMEOUT: u32 = 258;
pub const INFINITE: u32 = u32::MAX;
pub const CR_BUFFER_SMALL: u32 = 26;
pub const CR_SUCCESS: u32 = 0;
pub const CM_GET_DEVICE_INTERFACE_LIST_PRESENT: u32 = 0;
pub const CM_LOCATE_DEVNODE_NORMAL: u32 = 0;
pub const DEVPROP_TYPE_STRING: u32 = 18;
pub const DEVPROP_TYPE_STRING_LIST: u32 = 0x2012;
pub const HIDP_STATUS_SUCCESS: i32 = 0x110000;

#[repr(C)]
#[derive(Default)]
pub struct OVERLAPPED {
    pub internal: [usize; 2],
    pub offsets: [u32; 2],
    pub hEvent: HANDLE,
}
#[repr(C)]
#[derive(Default)]
pub struct HIDD_ATTRIBUTES {
    pub Size: u32,
    pub VendorID: u16,
    pub ProductID: u16,
    pub VersionNumber: u16,
}
#[repr(C)]
#[derive(Default)]
pub struct HIDP_CAPS {
    pub Usage: u16,
    pub UsagePage: u16,
    pub InputReportByteLength: u16,
    pub OutputReportByteLength: u16,
    pub FeatureReportByteLength: u16,
    reserved: [u16; 17],
    counts: [u16; 10],
}
#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct GUID(u32, u16, u16, [u8; 8]);
impl GUID {
    pub const fn from_u128(n: u128) -> Self {
        Self(
            (n >> 96) as u32,
            (n >> 80) as u16,
            (n >> 64) as u16,
            (n as u64).to_be_bytes(),
        )
    }
}
#[repr(C)]
pub struct DEVPROPKEY {
    pub fmtid: GUID,
    pub pid: u32,
}
const DEVICE: GUID = GUID::from_u128(0xa45c254e_df1c_4efd_8020_67d146a850e0);
pub const DEVPKEY_Device_HardwareIds: DEVPROPKEY = DEVPROPKEY {
    fmtid: DEVICE,
    pid: 3,
};
pub const DEVPKEY_Device_CompatibleIds: DEVPROPKEY = DEVPROPKEY {
    fmtid: DEVICE,
    pid: 4,
};
pub const DEVPKEY_Device_Manufacturer: DEVPROPKEY = DEVPROPKEY {
    fmtid: DEVICE,
    pid: 13,
};
pub const DEVPKEY_Device_InstanceId: DEVPROPKEY = DEVPROPKEY {
    fmtid: GUID::from_u128(0x78c34fc8_104a_4aca_9ea4_524d52996e57),
    pid: 256,
};
pub const DEVPKEY_NAME: DEVPROPKEY = DEVPROPKEY {
    fmtid: GUID::from_u128(0xb725f130_47ef_101a_a5f1_02608c9eebac),
    pid: 10,
};
const _: () = {
    assert!(size_of::<HIDD_ATTRIBUTES>() == 12);
    assert!(size_of::<HIDP_CAPS>() == 64);
    assert!(size_of::<DEVPROPKEY>() == 20);
    assert!(size_of::<OVERLAPPED>() == 3 * size_of::<usize>() + 8);
};
#[link(name = "hid")]
unsafe extern "system" {
    pub fn HidD_GetHidGuid(guid: *mut GUID);
    pub fn HidD_GetAttributes(h: HANDLE, attributes: *mut HIDD_ATTRIBUTES) -> u8;
    pub fn HidD_GetPreparsedData(h: HANDLE, out: *mut isize) -> u8;
    pub fn HidD_FreePreparsedData(data: isize) -> u8;
    pub fn HidP_GetCaps(data: isize, caps: *mut HIDP_CAPS) -> i32;
    pub fn HidD_GetManufacturerString(h: HANDLE, out: *mut c_void, len: u32) -> u8;
    pub fn HidD_GetProductString(h: HANDLE, out: *mut c_void, len: u32) -> u8;
    pub fn HidD_GetSerialNumberString(h: HANDLE, out: *mut c_void, len: u32) -> u8;
    pub fn HidD_SetFeature(h: HANDLE, data: *const c_void, len: u32) -> u8;
    pub fn HidD_SetNumInputBuffers(h: HANDLE, count: u32) -> u8;
}
#[link(name = "cfgmgr32")]
unsafe extern "system" {
    pub fn CM_Get_Device_Interface_List_SizeW(
        len: *mut u32,
        guid: *const GUID,
        id: *const u16,
        flags: u32,
    ) -> u32;
    pub fn CM_Get_Device_Interface_ListW(
        guid: *const GUID,
        id: *const u16,
        list: *mut u16,
        len: u32,
        flags: u32,
    ) -> u32;
    pub fn CM_Get_Device_Interface_PropertyW(
        path: *const u16,
        key: *const DEVPROPKEY,
        kind: *mut u32,
        out: *mut u8,
        len: *mut u32,
        flags: u32,
    ) -> u32;
    pub fn CM_Get_DevNode_PropertyW(
        node: u32,
        key: *const DEVPROPKEY,
        kind: *mut u32,
        out: *mut u8,
        len: *mut u32,
        flags: u32,
    ) -> u32;
    pub fn CM_Locate_DevNodeW(node: *mut u32, id: *const u16, flags: u32) -> u32;
    pub fn CM_Get_Parent(out: *mut u32, node: u32, flags: u32) -> u32;
}
#[link(name = "kernel32")]
unsafe extern "system" {
    pub fn CreateFileW(
        path: *const u16,
        access: u32,
        share: u32,
        sec: *const c_void,
        create: u32,
        flags: u32,
        template: HANDLE,
    ) -> HANDLE;
    pub fn CreateEventW(sec: *const c_void, manual: BOOL, state: BOOL, name: *const u16) -> HANDLE;
    pub fn ResetEvent(h: HANDLE) -> BOOL;
    pub fn WaitForSingleObject(h: HANDLE, ms: u32) -> u32;
    pub fn CancelIoEx(h: HANDLE, op: *mut OVERLAPPED) -> BOOL;
    pub fn GetOverlappedResult(h: HANDLE, op: *mut OVERLAPPED, n: *mut u32, wait: BOOL) -> BOOL;
    pub fn ReadFile(h: HANDLE, out: *mut u8, len: u32, n: *mut u32, op: *mut OVERLAPPED) -> BOOL;
    pub fn WriteFile(
        h: HANDLE,
        data: *const u8,
        len: u32,
        n: *mut u32,
        op: *mut OVERLAPPED,
    ) -> BOOL;
    pub fn DeviceIoControl(
        h: HANDLE,
        code: u32,
        data: *const c_void,
        len: u32,
        out: *mut c_void,
        size: u32,
        n: *mut u32,
        op: *mut OVERLAPPED,
    ) -> BOOL;
}
#[cfg(test)]
pub use pipe::*;
#[cfg(test)]
mod pipe {
    use super::*;
    pub const ERROR_PIPE_CONNECTED: u32 = 535;
    pub const PIPE_ACCESS_INBOUND: u32 = 1;
    pub const PIPE_TYPE_BYTE: u32 = 0;
    pub const PIPE_READMODE_BYTE: u32 = 0;
    pub const PIPE_WAIT: u32 = 0;
    unsafe extern "system" {
        pub fn CreateNamedPipeW(
            name: *const u16,
            access: u32,
            mode: u32,
            max: u32,
            out: u32,
            input: u32,
            ms: u32,
            sec: *const c_void,
        ) -> HANDLE;
        pub fn ConnectNamedPipe(h: HANDLE, op: *mut OVERLAPPED) -> BOOL;
    }
}
