//! Raw Input and HID report ABI from winuser.h, hidpi.h and hidsdi.h.
#![allow(
    non_camel_case_types,
    non_snake_case,
    non_upper_case_globals,
    clippy::upper_case_acronyms
)]
pub(crate) use deadlib_platform::win32::*;
use std::ffi::c_void;

// The keyboard arm is the largest member of the RID_DEVICE_INFO union.
#[repr(C)]
#[derive(Clone, Copy)]
pub union DeviceInfo {
    pub hid: RID_DEVICE_INFO_HID,
    keyboard: [u32; 6],
}

#[repr(C)]
#[derive(Clone, Copy)]
pub union UsageInfo {
    pub Range: UsageRange,
    pub NotRange: SingleUsage,
}

pub type HRAWINPUT = HANDLE;

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct HIDP_CAPS {
    pub Usage: u16,
    pub UsagePage: u16,
    pub InputReportByteLength: u16,
    pub OutputReportByteLength: u16,
    pub FeatureReportByteLength: u16,
    pub Reserved: [u16; 17],
    pub NumberLinkCollectionNodes: u16,
    pub NumberInputButtonCaps: u16,
    pub NumberInputValueCaps: u16,
    pub NumberInputDataIndices: u16,
    pub NumberOutputButtonCaps: u16,
    pub NumberOutputValueCaps: u16,
    pub NumberOutputDataIndices: u16,
    pub NumberFeatureButtonCaps: u16,
    pub NumberFeatureValueCaps: u16,
    pub NumberFeatureDataIndices: u16,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct HIDP_VALUE_CAPS {
    pub UsagePage: u16,
    pub ReportID: u8,
    pub IsAlias: u8,
    pub BitField: u16,
    pub LinkCollection: u16,
    pub LinkUsage: u16,
    pub LinkUsagePage: u16,
    pub IsRange: u8,
    pub IsStringRange: u8,
    pub IsDesignatorRange: u8,
    pub IsAbsolute: u8,
    pub HasNull: u8,
    pub Reserved: u8,
    pub BitSize: u16,
    pub ReportCount: u16,
    pub Reserved2: [u16; 5],
    pub UnitsExp: u32,
    pub Units: u32,
    pub LogicalMin: i32,
    pub LogicalMax: i32,
    pub PhysicalMin: i32,
    pub PhysicalMax: i32,
    pub Anonymous: UsageInfo,
}
impl Default for HIDP_VALUE_CAPS {
    fn default() -> Self {
        // SAFETY: this SDK output record contains only integers and integer arrays.
        unsafe { std::mem::zeroed() }
    }
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct UsageRange {
    pub UsageMin: u16,
    pub UsageMax: u16,
    pub StringMin: u16,
    pub StringMax: u16,
    pub DesignatorMin: u16,
    pub DesignatorMax: u16,
    pub DataIndexMin: u16,
    pub DataIndexMax: u16,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct SingleUsage {
    pub Usage: u16,
    pub Reserved1: u16,
    pub StringIndex: u16,
    pub Reserved2: u16,
    pub DesignatorIndex: u16,
    pub Reserved3: u16,
    pub DataIndex: u16,
    pub Reserved4: u16,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct RAWINPUTDEVICE {
    pub usUsagePage: u16,
    pub usUsage: u16,
    pub dwFlags: u32,
    pub hwndTarget: HWND,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct RAWINPUTDEVICELIST {
    pub hDevice: HANDLE,
    pub dwType: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct RAWINPUTHEADER {
    pub dwType: u32,
    pub dwSize: u32,
    pub hDevice: HANDLE,
    pub wParam: WPARAM,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct RAWKEYBOARD {
    pub MakeCode: u16,
    pub Flags: u16,
    pub Reserved: u16,
    pub VKey: u16,
    pub Message: u32,
    pub ExtraInformation: u32,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct RID_DEVICE_INFO {
    pub cbSize: u32,
    pub dwType: u32,
    pub Anonymous: DeviceInfo,
}
impl Default for RID_DEVICE_INFO {
    fn default() -> Self {
        // SAFETY: this SDK output record contains only integers and integer arrays.
        unsafe { std::mem::zeroed() }
    }
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct RID_DEVICE_INFO_HID {
    pub dwVendorId: u32,
    pub dwProductId: u32,
    pub dwVersionNumber: u32,
    pub usUsagePage: u16,
    pub usUsage: u16,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct WNDCLASSEXW {
    pub cbSize: u32,
    pub style: u32,
    pub lpfnWndProc: WNDPROC,
    pub cbClsExtra: i32,
    pub cbWndExtra: i32,
    pub hInstance: HINSTANCE,
    pub hIcon: HICON,
    pub hCursor: *mut c_void,
    pub hbrBackground: *mut c_void,
    pub lpszMenuName: PCWSTR,
    pub lpszClassName: PCWSTR,
    pub hIconSm: HICON,
}

// Devices / HumanInterfaceDevice
pub const HIDP_STATUS_SUCCESS: i32 = 0x110000_u32 as _;
pub const HIDP_STATUS_USAGE_NOT_FOUND: i32 = 0xC0110004_u32 as _;
pub const HidP_Input: i32 = 0;

// UI / Input
pub const RIDEV_DEVNOTIFY: u32 = 0x2000;
pub const RIDEV_INPUTSINK: u32 = 0x100;
pub const RIDEV_NOLEGACY: u32 = 0x30;
pub const RIDI_DEVICEINFO: u32 = 0x2000000b;
pub const RIDI_DEVICENAME: u32 = 0x20000007;
pub const RIDI_PREPARSEDDATA: u32 = 0x20000005;
pub const RID_INPUT: u32 = 0x10000003;
pub const RIM_TYPEHID: u32 = 2;
pub const RIM_TYPEKEYBOARD: u32 = 1;

// UI / WindowsAndMessaging
pub const RI_KEY_E0: u32 = 2;
pub const RI_KEY_E1: u32 = 4;
pub const WM_CREATE: u32 = 0x1;
pub const WM_DESTROY: u32 = 0x2;
pub const WM_INPUT: u32 = 0xff;
pub const WM_INPUT_DEVICE_CHANGE: u32 = 0xfe;

#[link(name = "hid")]
unsafe extern "system" {
    pub fn HidD_GetSerialNumberString(
        hiddeviceobject: HANDLE,
        buffer: *mut c_void,
        bufferlength: u32,
    ) -> u8;
    pub fn HidP_GetCaps(preparseddata: isize, capabilities: *mut HIDP_CAPS) -> i32;
    pub fn HidP_GetSpecificValueCaps(
        reporttype: i32,
        usagepage: u16,
        linkcollection: u16,
        usage: u16,
        valuecaps: *mut HIDP_VALUE_CAPS,
        valuecapslength: *mut u16,
        preparseddata: isize,
    ) -> i32;
    pub fn HidP_GetUsageValue(
        reporttype: i32,
        usagepage: u16,
        linkcollection: u16,
        usage: u16,
        usagevalue: *mut u32,
        preparseddata: isize,
        report: *const u8,
        reportlength: u32,
    ) -> i32;
    pub fn HidP_GetUsages(
        reporttype: i32,
        usagepage: u16,
        linkcollection: u16,
        usagelist: *mut u16,
        usagelength: *mut u32,
        preparseddata: isize,
        report: *mut u8,
        reportlength: u32,
    ) -> i32;
    pub fn HidP_GetValueCaps(
        reporttype: i32,
        valuecaps: *mut HIDP_VALUE_CAPS,
        valuecapslength: *mut u16,
        preparseddata: isize,
    ) -> i32;
    pub fn HidP_MaxUsageListLength(reporttype: i32, usagepage: u16, preparseddata: isize) -> u32;
}

#[link(name = "user32")]
unsafe extern "system" {
    pub fn GetMessageW(lpmsg: *mut MSG, hwnd: HWND, wmsgfiltermin: u32, wmsgfiltermax: u32)
    -> BOOL;
    pub fn GetRawInputData(
        hrawinput: HRAWINPUT,
        uicommand: u32,
        pdata: *mut c_void,
        pcbsize: *mut u32,
        cbsizeheader: u32,
    ) -> u32;
    pub fn GetRawInputDeviceInfoW(
        hdevice: HANDLE,
        uicommand: u32,
        pdata: *mut c_void,
        pcbsize: *mut u32,
    ) -> u32;
    pub fn GetRawInputDeviceList(
        prawinputdevicelist: *mut RAWINPUTDEVICELIST,
        puinumdevices: *mut u32,
        cbsize: u32,
    ) -> u32;
    pub fn MapVirtualKeyW(ucode: u32, umaptype: u32) -> u32;
    pub fn PostQuitMessage(nexitcode: i32);
    pub fn RegisterClassExW(param0: *const WNDCLASSEXW) -> u16;
    pub fn RegisterRawInputDevices(
        prawinputdevices: *const RAWINPUTDEVICE,
        uinumdevices: u32,
        cbsize: u32,
    ) -> BOOL;
}
