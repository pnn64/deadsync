//! Device discovery and report I/O for host HID devices.
#[cfg(windows)]
mod windows;
#[cfg(windows)]
use windows as platform;
#[cfg(target_os = "linux")]
#[path = "linux.rs"]
mod platform;
#[cfg(target_os = "macos")]
#[path = "macos.rs"]
mod platform;
#[cfg(target_os = "freebsd")]
#[path = "freebsd.rs"]
mod platform;

#[cfg(any(test, target_os = "macos", target_os = "freebsd"))]
mod reports;
pub use platform::HidDevice;
use std::{
    ffi::{CStr, CString},
    fmt, io,
};

pub const MAX_REPORT_DESCRIPTOR_SIZE: usize = 4096;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BusType {
    Unknown,
    Usb,
    Bluetooth,
    I2c,
    Spi,
}

#[derive(Debug)]
pub enum HidError {
    HidApiError {
        message: String,
    },
    IoError {
        error: io::Error,
    },
    #[cfg(any(not(windows), test))]
    InvalidZeroSizeData,
    #[cfg(any(not(windows), test))]
    IncompleteSendError {
        sent: usize,
        all: usize,
    },
}

impl fmt::Display for HidError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::HidApiError { message } => write!(f, "hidapi error: {message}"),
            Self::IoError { error } => error.fmt(f),
            #[cfg(any(not(windows), test))]
            Self::InvalidZeroSizeData => f.write_str("Invalid data: size can not be 0"),
            #[cfg(any(not(windows), test))]
            Self::IncompleteSendError { sent, all } => write!(
                f,
                "Failed to send all data: only sent {sent} out of {all} bytes"
            ),
        }
    }
}

impl std::error::Error for HidError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::IoError { error } => Some(error),
            _ => None,
        }
    }
}

impl From<io::Error> for HidError {
    fn from(error: io::Error) -> Self {
        Self::IoError { error }
    }
}

pub type HidResult<T> = Result<T, HidError>;

#[derive(Clone, Debug)]
pub struct DeviceInfo {
    path: CString,
    vendor: u16,
    product_id: u16,
    release: u16,
    manufacturer: Option<String>,
    product: Option<String>,
    serial: Option<String>,
    usage_page: u16,
    usage: u16,
    interface: i32,
    bus: BusType,
}

impl DeviceInfo {
    pub fn path(&self) -> &CStr {
        &self.path
    }

    pub fn vendor_id(&self) -> u16 {
        self.vendor
    }

    pub fn product_id(&self) -> u16 {
        self.product_id
    }

    pub fn release_number(&self) -> u16 {
        self.release
    }

    pub fn manufacturer_string(&self) -> Option<&str> {
        self.manufacturer.as_deref()
    }

    pub fn product_string(&self) -> Option<&str> {
        self.product.as_deref()
    }

    pub fn serial_number(&self) -> Option<&str> {
        self.serial.as_deref()
    }

    pub fn usage_page(&self) -> u16 {
        self.usage_page
    }

    pub fn usage(&self) -> u16 {
        self.usage
    }

    pub fn interface_number(&self) -> i32 {
        self.interface
    }

    pub fn bus_type(&self) -> BusType {
        self.bus
    }

    pub fn open_device(&self, api: &HidApi) -> HidResult<HidDevice> {
        api.open_path(self.path())
    }
}

#[cfg(any(not(windows), test))]
fn error(message: impl Into<String>) -> HidError {
    HidError::HidApiError {
        message: message.into(),
    }
}

pub struct HidApi {
    devices: Vec<DeviceInfo>,
}

impl HidApi {
    /// Enumerates the present HID interfaces.
    pub fn new() -> HidResult<Self> {
        let mut api = Self {
            devices: Vec::new(),
        };
        api.refresh_devices()?;
        Ok(api)
    }

    /// Replaces the device list with the interfaces currently present.
    pub fn refresh_devices(&mut self) -> HidResult<()> {
        self.devices.clear();
        platform::enumerate(&mut self.devices)
    }

    pub fn device_list(&self) -> impl Iterator<Item = &DeviceInfo> {
        self.devices.iter()
    }

    /// Opens an interface independently, allowing separate reader and writer handles.
    pub fn open_path(&self, path: &CStr) -> HidResult<HidDevice> {
        HidDevice::open(path)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn native_api_enumerates_and_refreshes_hid_interfaces() -> HidResult<()> {
        let mut api = HidApi::new()?;
        api.refresh_devices()?;
        for device in api.device_list() {
            assert!(!device.path().to_bytes().is_empty());
        }
        Ok(())
    }
}
