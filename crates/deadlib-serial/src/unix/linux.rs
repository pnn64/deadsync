use super::{PollFd, check, ioctl};
use crate::{SerialPortInfo, SerialPortType, UsbPortInfo};
use std::ffi::{c_char, c_int, c_long, c_ulong};
use std::os::fd::RawFd;
use std::path::Path;
use std::{fs, io};

// Linux asm-generic TTY ABI used on x86, x86_64, ARM and AArch64.
pub(super) const TIOCEXCL: c_ulong = 0x540c;
pub(super) const TIOCNXCL: c_ulong = 0x540d;
pub(super) const TIOCMBIS: c_ulong = 0x5416;
pub(super) const FIONREAD: c_ulong = 0x541b;
pub(super) const TCIFLUSH: c_int = 0;
pub(super) const OPEN_FLAGS: c_int = 0x100 | 0x800; // O_NOCTTY | O_NONBLOCK
pub(super) const CREAD: u32 = 0x80;
pub(super) const CLOCAL: u32 = 0x800;

// libc uses NCCS=32, while the kernel TCGETS2/TCSETS2 ABI uses 19.
#[repr(C)]
pub(super) struct Settings<const N: usize> {
    pub(super) input: u32,
    pub(super) output: u32,
    pub(super) control: u32,
    pub(super) local: u32,
    line: u8,
    cc: [u8; N],
    ispeed: u32,
    ospeed: u32,
}

impl<const N: usize> Default for Settings<N> {
    fn default() -> Self {
        Self {
            input: 0,
            output: 0,
            control: 0,
            local: 0,
            line: 0,
            cc: [0; N],
            ispeed: 0,
            ospeed: 0,
        }
    }
}
pub(super) type Termios = Settings<32>;
type Termios2 = Settings<19>;
const _: () = assert!(size_of::<Termios>() == 60 && size_of::<Termios2>() == 44);

pub(super) fn configure(fd: RawFd) -> io::Result<()> {
    const TCGETS2: c_ulong = 0x802c542a;
    const TCSETS2: c_ulong = 0x402c542b;
    const IGNPAR: u32 = 4;
    const INPCK: u32 = 16;
    const IXON: u32 = 0x400;
    const IXOFF: u32 = 0x1000;
    const CSTOPB: u32 = 0x40;
    const PARENB: u32 = 0x100;
    const PARODD: u32 = 0x200;
    const CRTSCTS: u32 = 0x8000_0000;
    const CS8: u32 = 0x30;
    const CBAUD: u32 = 0x100f;
    const CIBAUD: u32 = CBAUD << 16;
    const BOTHER: u32 = 0x1000;
    let mut t = Termios2::default();
    // SAFETY: both ioctl requests encode the 44-byte kernel layout above.
    check(unsafe { ioctl(fd, TCGETS2, &raw mut t) })?;
    t.input = (t.input & !(INPCK | IXON | IXOFF)) | IGNPAR;
    t.control &= !(CSTOPB | PARENB | PARODD | CRTSCTS | CBAUD | CIBAUD);
    t.control |= CS8 | BOTHER;
    t.ispeed = 115_200;
    t.ospeed = 115_200;
    check(unsafe { ioctl(fd, TCSETS2, &raw const t) })
}

unsafe extern "C" {
    fn readlink(name: *const c_char, buf: *mut u8, len: usize) -> isize;
    fn ppoll(
        fds: *mut PollFd,
        count: c_ulong,
        timeout: *const [c_long; 2],
        mask: *const [c_ulong; 128 / size_of::<c_ulong>()],
    ) -> c_int;
}

#[inline]
pub(super) fn wait(p: &mut PollFd, ms: u32) -> c_int {
    let ts = [(ms / 1000) as c_long, (ms % 1000) as c_long * 1_000_000];
    static EMPTY: [c_ulong; 128 / size_of::<c_ulong>()] = [0; 128 / size_of::<c_ulong>()];
    // SAFETY: one valid descriptor, a timespec and an empty native sigset.
    unsafe { ppoll(p, 1, &ts, &EMPTY) }
}

fn attribute(dir: &Path, key: &str) -> Option<String> {
    Some(fs::read_to_string(dir.join(key)).ok()?.trim().to_owned())
}

// Linux sysfs exposes the bus as the final component of the subsystem
// link. Avoid realpath's ancestor traversal and a heap buffer per link.
enum Bus {
    Usb,
    Converter,
    Other,
}

fn bus(device: &Path) -> Option<Bus> {
    let mut path = [0u8; 256];
    let mut link = [0u8; 256];
    let bytes = device.as_os_str().as_encoded_bytes();
    let suffix = b"/subsystem\0";
    if bytes.len() + suffix.len() <= path.len() {
        path[..bytes.len()].copy_from_slice(bytes);
        path[bytes.len()..][..suffix.len()].copy_from_slice(suffix);
        // SAFETY: the name is NUL terminated. readlink writes at most
        // link.len() bytes and does not append a terminator.
        let n = unsafe { readlink(path.as_ptr().cast(), link.as_mut_ptr(), link.len()) };
        if n < 0 {
            return None;
        }
        if (n as usize) < link.len() {
            let bus = link[..n as usize].rsplit(|&b| b == b'/').next()?;
            return classify_bus(bus);
        }
    }
    let subsystem = device.join("subsystem").canonicalize().ok()?;
    classify_bus(subsystem.file_name()?.as_encoded_bytes())
}

fn classify_bus(bus: &[u8]) -> Option<Bus> {
    match bus {
        b"usb" => Some(Bus::Usb),
        b"usb-serial" => Some(Bus::Converter),
        b"amba" | b"pci" | b"pnp" | b"serial-base" => Some(Bus::Other),
        _ => None,
    }
}

fn classify(device: &Path) -> Option<SerialPortType> {
    let usb_serial = match bus(device)? {
        Bus::Usb => false,
        Bus::Converter => true,
        Bus::Other => return Some(SerialPortType::Unknown),
    };
    let path = device.canonicalize().ok()?;
    let interface = if usb_serial { path.parent()? } else { &path };
    let board = interface.parent()?;
    Some(SerialPortType::UsbPort(UsbPortInfo {
        vid: u16::from_str_radix(&attribute(board, "idVendor")?, 16).ok()?,
        pid: u16::from_str_radix(&attribute(board, "idProduct")?, 16).ok()?,
        serial_number: attribute(board, "serial"),
        product: attribute(board, "product"),
        manufacturer: attribute(board, "manufacturer"),
    }))
}

fn scan(tty: &Path, dev: &Path) -> io::Result<Vec<SerialPortInfo>> {
    let mut ports = Vec::new();
    let mut path = std::path::PathBuf::with_capacity(tty.as_os_str().len() + 40);
    path.push(tty);
    for entry in fs::read_dir(tty)? {
        let name = entry?.file_name();
        let kind = if name.as_encoded_bytes().starts_with(b"rfcomm") {
            SerialPortType::Unknown
        } else {
            path.push(&name);
            path.push("device");
            let kind = if path.is_dir() { classify(&path) } else { None };
            path.pop();
            path.pop();
            let Some(kind) = kind else {
                continue;
            };
            kind
        };
        let node = dev.join(name);
        if node.exists() {
            ports.push(SerialPortInfo {
                port_name: node.to_string_lossy().into_owned(),
                port_type: kind,
            });
        }
    }
    Ok(ports)
}
pub fn available_ports() -> io::Result<Vec<SerialPortInfo>> {
    scan(Path::new("/sys/class/tty"), Path::new("/dev"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::symlink;

    #[test]
    fn usb_and_converter_ids_come_from_the_board() {
        let root = std::env::temp_dir().join(format!("deadlib-serial-{}", std::process::id()));
        fs::create_dir(&root).unwrap();
        let tty = root.join("tty");
        let dev = root.join("dev");
        let board = root.join("board");
        let interface = board.join("interface");
        let converter = interface.join("ttyUSB0");
        for dir in [
            &tty,
            &dev,
            &converter,
            &root.join("usb"),
            &root.join("usb-serial"),
        ] {
            fs::create_dir_all(dir).unwrap();
        }
        symlink(root.join("usb"), interface.join("subsystem")).unwrap();
        symlink(root.join("usb-serial"), converter.join("subsystem")).unwrap();
        for (key, value) in [
            ("idVendor", "16c0\n"),
            ("idProduct", "0486\n"),
            ("serial", " abc-01\n"),
            ("manufacturer", "Mock\n"),
            ("product", "Board\n"),
        ] {
            fs::write(board.join(key), value).unwrap();
        }
        for (name, target) in [
            ("ttyUSB0", &converter),
            ("ttyACM0", &interface),
            ("ttyACM1", &interface),
        ] {
            fs::create_dir(tty.join(name)).unwrap();
            symlink(target, tty.join(name).join("device")).unwrap();
            if name != "ttyACM1" {
                fs::File::create(dev.join(name)).unwrap();
            }
        }
        let ports = scan(&tty, &dev).unwrap();
        fs::remove_dir_all(&root).unwrap();
        assert_eq!(ports.len(), 2);
        for p in ports {
            assert_eq!(
                p.port_type,
                SerialPortType::UsbPort(UsbPortInfo {
                    vid: 0x16c0,
                    pid: 0x0486,
                    serial_number: Some("abc-01".into()),
                    manufacturer: Some("Mock".into()),
                    product: Some("Board".into())
                })
            );
        }
    }
}
