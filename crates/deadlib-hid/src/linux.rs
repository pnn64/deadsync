//! Linux hidraw. The kernel exposes the HID parent, USB attributes and
//! descriptor in sysfs even when the caller cannot open the device node.
use crate::{BusType, DeviceInfo, HidError, HidResult, MAX_REPORT_DESCRIPTOR_SIZE, error};
use std::{
    cell::{Cell, OnceCell},
    ffi::{CStr, CString, c_int, c_ulong},
    fs::{self, File, OpenOptions},
    io::{self, Read, Write},
    os::{fd::AsRawFd, unix::ffi::OsStrExt},
    path::Path,
};

#[repr(C)]
struct PollFd {
    fd: c_int,
    events: i16,
    revents: i16,
}
#[repr(C)]
struct Descriptor {
    size: u32,
    bytes: [u8; MAX_REPORT_DESCRIPTOR_SIZE],
}
unsafe extern "C" {
    fn poll(fds: *mut PollFd, count: c_ulong, ms: c_int) -> c_int;
    fn ioctl(fd: c_int, req: c_ulong, ...) -> c_int;
}
// linux/hidraw.h, asm-generic/ioctl.h (x86, arm and riscv)
const SIZE: c_ulong = 0x8004_4801;
const DESCRIPTOR: c_ulong = 0x9004_4802;
const SEND: c_ulong = 0xc000_4806;
const GET: c_ulong = 0xc000_4807;

#[cold]
fn errno(prefix: &str) -> HidError {
    let e = io::Error::last_os_error().to_string();
    error(format!(
        "{prefix}{}",
        e.split(" (os error ").next().unwrap()
    ))
}

#[derive(Debug)]
pub struct HidDevice {
    file: File,
    blocking: Cell<bool>,
    info: OnceCell<DeviceInfo>,
}

impl HidDevice {
    pub(super) fn open(path: &CStr) -> HidResult<Self> {
        let file = OpenOptions::new()
            .read(true)
            .write(true)
            .open(std::ffi::OsStr::from_bytes(path.to_bytes()))
            .map_err(|e| {
                error(format!(
                    "Failed to open a device with path '{}': {}",
                    path.to_string_lossy(),
                    e.to_string().split(" (os error ").next().unwrap()
                ))
            })?;
        let mut size = 0i32;
        // SAFETY: this read-only ioctl writes a single int.
        if unsafe { ioctl(file.as_raw_fd(), SIZE, &mut size) } < 0 {
            let err = io::Error::last_os_error();
            return Err(error(format!(
                "ioctl(GRDESCSIZE) error for '{}', not a HIDRAW device?: {}",
                path.to_string_lossy(),
                err.to_string().split(" (os error ").next().unwrap()
            )));
        }
        Ok(Self {
            file,
            blocking: Cell::new(true),
            info: OnceCell::new(),
        })
    }
    pub fn set_blocking_mode(&self, blocking: bool) -> HidResult<()> {
        self.blocking.set(blocking);
        Ok(())
    }
    #[inline]
    pub fn read(&self, output: &mut [u8]) -> HidResult<usize> {
        self.read_timeout(output, if self.blocking.get() { -1 } else { 0 })
    }
    #[inline]
    pub fn read_timeout(&self, output: &mut [u8], ms: i32) -> HidResult<usize> {
        if ms >= 0 {
            let mut fd = PollFd {
                fd: self.file.as_raw_fd(),
                events: 1,
                revents: 0,
            };
            // SAFETY: one live pollfd for the lifetime of the call.
            match unsafe { poll(&mut fd, 1, ms) } {
                0 => return Ok(0),
                -1 => return Err(errno("")),
                _ if fd.revents & (8 | 16 | 32) != 0 => {
                    return Err(error(
                        "hid_read_timeout: unexpected poll error (device disconnected)",
                    ));
                }
                _ => {}
            }
        }
        match (&self.file).read(output) {
            Err(e) if matches!(e.raw_os_error(), Some(11 | 115)) => Ok(0),
            Err(_) => Err(errno("")),
            Ok(n) => Ok(n),
        }
    }
    #[inline]
    pub fn write(&self, data: &[u8]) -> HidResult<usize> {
        if data.is_empty() {
            return Err(HidError::InvalidZeroSizeData);
        }
        (&self.file).write(data).map_err(|_| errno(""))
    }
    #[inline]
    pub fn send_feature_report(&self, data: &[u8]) -> HidResult<()> {
        if data.is_empty() {
            return Err(HidError::InvalidZeroSizeData);
        }
        let req = feature(SEND, data.len())?;
        // SAFETY: HIDIOCSFEATURE reads the exact slice length encoded in req.
        let n = unsafe { ioctl(self.file.as_raw_fd(), req, data.as_ptr()) };
        if n < 0 {
            return Err(errno("ioctl (SFEATURE): "));
        }
        if n as usize != data.len() {
            return Err(HidError::IncompleteSendError {
                sent: n as usize,
                all: data.len(),
            });
        }
        Ok(())
    }
    #[inline]
    pub fn get_feature_report(&self, data: &mut [u8]) -> HidResult<usize> {
        let req = feature(GET, data.len())?;
        // SAFETY: the report ID is in byte zero and data is writable for the encoded length.
        let n = unsafe { ioctl(self.file.as_raw_fd(), req, data.as_mut_ptr()) };
        if n < 0 {
            Err(errno("ioctl (GFEATURE): "))
        } else {
            Ok(n as usize)
        }
    }
    pub fn get_report_descriptor(&self, out: &mut [u8]) -> HidResult<usize> {
        let mut desc = Descriptor {
            size: 0,
            bytes: [0; MAX_REPORT_DESCRIPTOR_SIZE],
        };
        let fd = self.file.as_raw_fd();
        // SAFETY: both out parameters have the layouts specified by hidraw.h.
        if unsafe { ioctl(fd, SIZE, &mut desc.size) } < 0 {
            return Err(errno("ioctl(GRDESCSIZE): "));
        }
        if unsafe { ioctl(fd, DESCRIPTOR, &mut desc) } < 0 {
            return Err(errno("ioctl(GRDESC): "));
        }
        let n = out.len().min(desc.size as usize).min(desc.bytes.len());
        out[..n].copy_from_slice(&desc.bytes[..n]);
        Ok(n)
    }
    fn info(&self) -> HidResult<&DeviceInfo> {
        if let Some(info) = self.info.get() {
            return Ok(info);
        }
        use std::os::unix::fs::MetadataExt;
        let dev = self.file.metadata()?.rdev();
        let major = (dev >> 8) & 0xfff;
        let minor = (dev & 255) | ((dev >> 12) & 0xfff00);
        let raw = fs::canonicalize(format!("/sys/dev/char/{major}:{minor}"))?;
        let info = metadata(&raw).ok_or_else(|| error("Unable to create device info"))?;
        Ok(self.info.get_or_init(|| info))
    }
    pub fn get_manufacturer_string(&self) -> HidResult<Option<String>> {
        Ok(string(self.info()?.manufacturer_string()))
    }
    pub fn get_product_string(&self) -> HidResult<Option<String>> {
        Ok(string(self.info()?.product_string()))
    }
    pub fn get_serial_number_string(&self) -> HidResult<Option<String>> {
        Ok(string(self.info()?.serial_number()))
    }
}

fn string(s: Option<&str>) -> Option<String> {
    Some(s.unwrap_or_default().chars().take(127).collect())
}
#[cold]
fn invalid_length() -> HidError {
    error("Invalid feature report length")
}

#[inline]
fn feature(op: c_ulong, len: usize) -> HidResult<c_ulong> {
    if len >= 1 << 14 {
        return Err(invalid_length());
    }
    Ok(op | ((len as c_ulong) << 16))
}

pub(super) fn enumerate(devices: &mut Vec<DeviceInfo>) -> HidResult<()> {
    let root = Path::new("/sys/class/hidraw");
    let Ok(entries) = fs::read_dir(root) else {
        return Ok(());
    };
    let mut paths: Vec<_> = entries
        .flatten()
        .filter_map(|e| {
            child(root, e.file_name().as_bytes(), &mut [0; 4096])?
                .canonicalize()
                .ok()
        })
        .collect();
    // udev emits these records in syspath order, not hidraw minor order.
    paths.sort_unstable();
    devices.reserve(paths.len());
    for path in paths {
        append(&path, devices);
    }
    Ok(())
}

fn append(path: &Path, devices: &mut Vec<DeviceInfo>) {
    let Some(mut info) = metadata(path) else {
        return;
    };
    let mut descriptor = [0; MAX_REPORT_DESCRIPTOR_SIZE];
    let len =
        read_attribute(path, b"device/report_descriptor", &mut descriptor).unwrap_or_default();
    let mut usages = usages(&descriptor[..len]);
    (info.usage_page, info.usage) = usages.next().unwrap_or_default();
    let first = devices.len();
    devices.push(info);
    for (usage_page, usage) in usages {
        devices.push(DeviceInfo {
            usage_page,
            usage,
            ..devices[first].clone()
        });
    }
}

// sysfs text attributes fit in one page. Borrow a reusable path and
// read into caller storage so the reported file size (often 4 KiB) never
// determines a retained string's capacity.
fn child<'a>(root: &Path, name: &[u8], buf: &'a mut [u8]) -> Option<&'a Path> {
    let prefix = root.as_os_str().as_bytes();
    let len = prefix.len() + 1 + name.len();
    let out = buf.get_mut(..len)?;
    out[..prefix.len()].copy_from_slice(prefix);
    out[prefix.len()] = b'/';
    out[prefix.len() + 1..].copy_from_slice(name);
    Some(Path::new(std::ffi::OsStr::from_bytes(out)))
}
fn read_attribute(dir: &Path, key: &[u8], data: &mut [u8]) -> Option<usize> {
    File::open(child(dir, key, &mut [0; 4096])?)
        .ok()?
        .read(data)
        .ok()
}
fn attribute<'a>(dir: &Path, key: &[u8], buf: &'a mut [u8]) -> Option<&'a str> {
    let n = read_attribute(dir, key, buf)?;
    let bytes = &buf[..n];
    Some(std::str::from_utf8(bytes.strip_suffix(b"\n").unwrap_or(bytes)).unwrap_or_default())
}

fn metadata(raw: &Path) -> Option<DeviceInfo> {
    let hid = raw.parent()?.parent()?;
    let mut page = [0; 4096];
    let len = read_attribute(hid, b"uevent", &mut page)?;
    let event = &page[..len];
    let value = |key: &[u8]| {
        event
            .split(|&b| b == b'\n')
            .find_map(|line| line.strip_prefix(key))
            .map(|v| std::str::from_utf8(v).unwrap_or_default())
    };
    let mut fields = value(b"HID_ID=")?.split(':');
    let mut next = || u32::from_str_radix(fields.next()?, 16).ok();
    let bus = match next()? {
        3 => BusType::Usb,
        5 => BusType::Bluetooth,
        0x18 => BusType::I2c,
        0x1c => BusType::Spi,
        _ => return None,
    };
    let mut info = DeviceInfo {
        path: {
            let name = raw.file_name()?.as_bytes();
            let mut path = Vec::with_capacity(name.len() + 6);
            path.extend_from_slice(b"/dev/");
            path.extend_from_slice(name);
            CString::new(path).ok()?
        },
        vendor: next()? as u16,
        product_id: next()? as u16,
        release: 0,
        interface: -1,
        manufacturer: Some(String::new()),
        product: None,
        serial: Some(value(b"HID_UNIQ=")?.into()),
        usage_page: 0,
        usage: 0,
        bus,
    };
    let name = value(b"HID_NAME=")?;
    if bus == BusType::Usb {
        let mut buf = [0; 4096];
        for parent in hid.ancestors().skip(1) {
            if let Some(bcd) = attribute(parent, b"bcdDevice", &mut buf) {
                info.release = u16::from_str_radix(bcd, 16).unwrap_or_default();
                info.product = attribute(parent, b"product", &mut buf).map(str::to_owned);
                info.manufacturer = attribute(parent, b"manufacturer", &mut buf).map(str::to_owned);
                return Some(info);
            }
            if info.interface < 0
                && let Some(n) = attribute(parent, b"bInterfaceNumber", &mut buf)
            {
                info.interface = i32::from_str_radix(n, 16).unwrap_or_default();
            }
        }
        // Virtual USB devices created through uhid lack a USB ancestor.
        info.bus = BusType::Unknown;
        info.interface = -1;
    }
    info.product = Some(name.into());
    Some(info)
}

// Only top-level collections represent independently enumerable usages.
// Global usage pages persist between collections, local usages do not.
fn usages(mut bytes: &[u8]) -> impl Iterator<Item = (u16, u16)> + '_ {
    let mut page = None;
    let mut first = true;
    std::iter::from_fn(move || {
        let initial = std::mem::take(&mut first);
        let mut usage = None;
        let mut depth = 0usize;
        while let Some((&tag, rest)) = bytes.split_first() {
            if tag & 0xf0 == 0xf0 {
                bytes = rest.get(2 + *rest.first()? as usize..)?;
                continue;
            }
            let n = [0, 1, 2, 4][(tag & 3) as usize];
            let (item, next) = rest.split_at_checked(n)?;
            bytes = next;
            let number = |b: &[u8]| {
                u16::from_le_bytes([
                    b.first().copied().unwrap_or(0),
                    b.get(1).copied().unwrap_or(0),
                ])
            };
            match tag & 0xfc {
                0xa0 => depth += 1,
                0xc0 if depth > 0 => {
                    depth -= 1;
                    if depth == 0
                        && let Some(pair) = page.zip(usage)
                    {
                        return Some(pair);
                    }
                }
                4 if depth == 0 => page = Some(number(item)),
                8 if depth == 0 => {
                    usage = Some(number(item));
                    if n == 4 {
                        page = Some(number(&item[2..]))
                    }
                }
                _ => {}
            }
        }
        if initial && depth == 0 {
            page.zip(usage)
        } else {
            None
        }
    })
}

#[cfg(test)]
#[path = "linux/tests.rs"]
mod tests;
