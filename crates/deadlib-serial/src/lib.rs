//! Synchronous serial I/O for USB boards. No background thread, buffering or
//! heap allocation on successful transfers. Device selection and framing belong to the caller.
#![deny(unsafe_op_in_unsafe_fn)]

#[cfg(windows)]
mod windows;
#[cfg(windows)]
pub use windows::{Port, available_ports};

#[cfg(any(target_os = "linux", target_os = "freebsd", target_os = "macos"))]
mod unix;
#[cfg(any(target_os = "linux", target_os = "freebsd", target_os = "macos"))]
pub use unix::{Port, available_ports};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SerialPortInfo {
    pub port_name: String,
    pub port_type: SerialPortType,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SerialPortType {
    UsbPort(UsbPortInfo),
    Unknown,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UsbPortInfo {
    pub vid: u16,
    pub pid: u16,
    pub serial_number: Option<String>,
    pub manufacturer: Option<String>,
    pub product: Option<String>,
}

#[cfg(any(
    windows,
    target_os = "linux",
    target_os = "freebsd",
    target_os = "macos"
))]
fn timeout() -> std::io::Error {
    std::io::Error::new(std::io::ErrorKind::TimedOut, "Operation timed out")
}

// Port setup errors are shown verbatim in device diagnostics. Keep the
// native message without std's additional numeric OS error suffix.
fn diagnostic(e: std::io::Error) -> std::io::Error {
    if e.raw_os_error().is_none() {
        return e;
    }
    // The historic serial diagnostics use the traditional errno names.
    // These differ from strerror on otherwise identical devices.
    #[cfg(unix)]
    match e.raw_os_error() {
        Some(5) => return std::io::Error::other("I/O error"), // EIO
        Some(25) => return std::io::Error::other("Not a typewriter"), // ENOTTY
        Some(16) => {
            return std::io::Error::new(std::io::ErrorKind::NotFound, "Device or resource busy");
        }
        _ if e.kind() == std::io::ErrorKind::WouldBlock => {
            return std::io::Error::new(e.kind(), "Try again");
        }
        _ => {}
    }
    let message = e.to_string();
    std::io::Error::new(
        e.kind(),
        message
            .rsplit_once(" (os error ")
            .map_or(message.as_str(), |(text, _)| text)
            .to_owned(),
    )
}
