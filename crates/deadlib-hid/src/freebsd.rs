//! FreeBSD's base libusb, using the same port/configuration paths as the
//! previous transport. Enumeration does not claim devices or detach drivers.
//! Xbox compatibility IDs from HIDAPI libusb, copyright 2009 Alan Ott,
//! Signal 11 Software. All rights reserved. See LICENSE-hidapi-usb.
#[path = "freebsd/ffi.rs"]
mod ffi;
#[path = "freebsd/lang.rs"]
mod lang;
use crate::{
    BusType, DeviceInfo, HidError, HidResult, MAX_REPORT_DESCRIPTOR_SIZE, error,
    reports::{Reports, split_report},
};
use ffi::*;
use std::{
    cell::Cell,
    ffi::{CStr, CString},
    fmt::Write,
    ptr::null_mut,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    thread,
};

fn failure() -> HidError {
    error("hid_error is not implemented yet")
}

struct Context(Ptr);
impl Drop for Context {
    fn drop(&mut self) {
        unsafe { libusb_exit(self.0) }
    }
}
// SAFETY: libusb contexts support event handling on a separate thread.
unsafe impl Send for Context {}
unsafe impl Sync for Context {}
struct Handle {
    raw: Ptr,
    context: Arc<Context>,
    claimed: Option<u8>,
}
impl Drop for Handle {
    fn drop(&mut self) {
        unsafe {
            if let Some(n) = self.claimed {
                libusb_release_interface(self.raw, n.into());
            }
            libusb_close(self.raw);
        }
    }
}
// SAFETY: libusb supports simultaneous synchronous writes and asynchronous
// reads. The owning device drains the read before closing the handle.
unsafe impl Send for Handle {}

fn supported(vid: u16, s: &Setting) -> bool {
    match (s.class, s.subclass, s.protocol) {
        (3, _, _) => true,
        (255, 93, 1 | 129) => matches!(
            vid,
            0x0079
                | 0x044f
                | 0x045e
                | 0x046d
                | 0x056e
                | 0x06a3
                | 0x0738
                | 0x07ff
                | 0x0e6f
                | 0x0f0d
                | 0x1038
                | 0x11c9
                | 0x12ab
                | 0x1430
                | 0x146b
                | 0x1532
                | 0x15e4
                | 0x162e
                | 0x1689
                | 0x1949
                | 0x1bad
                | 0x20d6
                | 0x24c6
                | 0x2c22
                | 0x2dc8
                | 0x9886
        ),
        (255, 71, 208) if s.number == 0 => matches!(
            vid,
            0x044f
                | 0x045e
                | 0x0738
                | 0x0e6f
                | 0x0f0d
                | 0x10f5
                | 0x1532
                | 0x20d6
                | 0x24c6
                | 0x2dc8
                | 0x2e24
                | 0x3537
        ),
        _ => false,
    }
}
fn settings(config: &Config) -> impl Iterator<Item = &Setting> {
    // SAFETY: libusb owns both arrays for the lifetime of the configuration.
    unsafe {
        (0..config.count).flat_map(|i| {
            let interface = &*config.interfaces.add(i as usize);
            (0..interface.count).map(move |j| &*interface.settings.add(j as usize))
        })
    }
}

fn scan<T>(
    mut visit: impl FnMut(
        CString,
        Descriptor,
        &Config,
        &Setting,
        &dyn Fn() -> Option<Handle>,
    ) -> Option<T>,
) -> HidResult<Option<T>> {
    let mut ctx = null_mut();
    let mut list = null_mut();
    // SAFETY: list and configuration references never escape this traversal.
    // libusb_open takes its own reference to the device.
    unsafe {
        if libusb_init(&mut ctx) != 0 {
            return Err(failure());
        }
        let context = Arc::new(Context(ctx));
        let count = libusb_get_device_list(ctx, &mut list);
        if count < 0 {
            return Ok(None);
        }
        let mut result = None;
        for i in 0..count {
            let dev = *list.offset(i);
            let mut desc = Descriptor::default();
            let mut config = null_mut();
            if libusb_get_device_descriptor(dev, &mut desc) < 0 {
                continue;
            }
            if libusb_get_active_config_descriptor(dev, &mut config) < 0
                && libusb_get_config_descriptor(dev, 0, &mut config) < 0
            {
                continue;
            }
            let open = || {
                let mut raw = null_mut();
                (libusb_open(dev, &mut raw) == 0).then(|| Handle {
                    raw,
                    context: context.clone(),
                    claimed: None,
                })
            };
            for s in settings(&*config).filter(|s| supported(desc.vendor, s)) {
                let mut ports = [0; 8];
                let n = libusb_get_port_numbers(dev, ports.as_mut_ptr(), 8);
                let mut path = String::with_capacity(40);
                if n > 0 {
                    write!(path, "{}-{}", libusb_get_bus_number(dev), ports[0]).unwrap();
                    for port in &ports[1..n as usize] {
                        write!(path, ".{port}").unwrap()
                    }
                    write!(path, ":{}.{}", (*config).value, s.number).unwrap();
                }
                result = visit(CString::new(path).unwrap(), desc, &*config, s, &open);
                if result.is_some() {
                    break;
                }
            }
            libusb_free_config_descriptor(config);
            if result.is_some() {
                break;
            }
        }
        libusb_free_device_list(list, 1);
        Ok(result)
    }
}
fn string(handle: Ptr, index: u8) -> Option<String> {
    let mut buf = [0u8; 512];
    // SAFETY: the two-byte descriptor header precedes little-endian language
    // IDs or UTF-16 code units. Clamp by the actual bytes transferred.
    let n = unsafe { libusb_get_string_descriptor(handle, 0, 0, buf.as_mut_ptr(), 512) };
    let languages = buf.get(2..usize::try_from(n).ok()?)?.as_chunks::<2>().0;
    let preferred = lang::preferred();
    let locale = if languages.contains(&preferred.to_le_bytes()) {
        preferred
    } else {
        u16::from_le_bytes(*languages.first()?)
    };
    let n = unsafe { libusb_get_string_descriptor(handle, index, locale, buf.as_mut_ptr(), 512) };
    let units = buf.get(2..usize::try_from(n).ok()?)?.as_chunks::<2>().0;
    char::decode_utf16(units.iter().copied().map(u16::from_le_bytes))
        .collect::<Result<String, _>>()
        .ok()
}
pub(super) fn enumerate(devices: &mut Vec<DeviceInfo>) -> HidResult<()> {
    scan::<()>(|path, d, _, s, open| {
        let handle = open();
        let text = |index| {
            if index == 0 {
                None
            } else {
                string(handle.as_ref()?.raw, index)
            }
        };
        devices.push(DeviceInfo {
            path,
            vendor: d.vendor,
            product_id: d.product,
            release: d.release,
            manufacturer: text(d.manufacturer),
            product: text(d.name),
            serial: text(d.serial),
            usage: 0,
            usage_page: 0,
            interface: s.number.into(),
            bus: BusType::Usb,
        });
        None
    })?;
    Ok(())
}

fn report_size(mut extra: &[u8]) -> usize {
    while extra.len() >= 2 {
        let n = extra[0] as usize;
        if n < 2 || n > extra.len() {
            break;
        }
        if extra[1] == 0x21 && n >= 6 {
            for d in extra[6..n]
                .as_chunks::<3>()
                .0
                .iter()
                .take(extra[5] as usize)
            {
                if d[0] == 0x22 {
                    return usize::from(u16::from_le_bytes([d[1], d[2]]))
                        .min(MAX_REPORT_DESCRIPTOR_SIZE);
                }
            }
        }
        extra = &extra[n..];
    }
    MAX_REPORT_DESCRIPTOR_SIZE
}

fn initialize_controller(raw: Ptr, vid: u16, s: &Setting, c: &Config) {
    // Compatibility handshakes only for the vendor-specific interfaces matched above.
    unsafe {
        if s.class == 255 && s.subclass == 93 && vid == 0x0f0d {
            let mut buf = [0; 20];
            libusb_control_transfer(raw, 0xc1, 1, 0x100, 0, buf.as_mut_ptr(), 20, 100);
        }
        if s.class == 255 && s.subclass == 71 {
            for a in settings(c).filter(|a| (a.class, a.subclass, a.protocol) == (255, 71, 208)) {
                if (a.number == 0 && vid == 0x045e && a.alt == 1 || a.number != 0 && a.alt == 0)
                    && libusb_claim_interface(raw, a.number.into()) == 0
                {
                    libusb_set_interface_alt_setting(raw, a.number.into(), a.alt.into());
                    libusb_release_interface(raw, a.number.into());
                }
            }
        }
    }
}

struct Reader {
    reports: Reports,
    stopping: AtomicBool,
    finished: AtomicBool,
}
unsafe extern "C" fn completed(t: *mut Transfer) {
    // SAFETY: the worker owns the transfer and input buffer until this
    // callback retires it. libusb serializes completion for a given transfer.
    unsafe {
        let reader = &*(*t).user_data.cast::<Reader>();
        if (*t).status == 0 && (*t).actual >= 0 && (*t).actual <= (*t).length {
            reader.reports.push(std::slice::from_raw_parts(
                (*t).buffer,
                (*t).actual as usize,
            ));
        }
        if matches!((*t).status, 3 | 5)
            || reader.stopping.load(Ordering::Acquire)
            || libusb_submit_transfer(t) < 0
        {
            reader.reports.disconnect();
            reader.finished.store(true, Ordering::Release);
        }
    }
}

struct Pending {
    transfer: *mut Transfer,
    _buffer: Box<[u8]>,
    reader: Arc<Reader>,
    context: Arc<Context>,
}
// SAFETY: only the worker owns the transfer. Access to it during flight
// is restricted to libusb and its completion callback.
unsafe impl Send for Pending {}
impl Pending {
    fn run(self, ready: std::sync::mpsc::SyncSender<()>) {
        // SAFETY: cancel is asynchronous. Keep dispatching until completion.
        unsafe {
            if libusb_submit_transfer(self.transfer) != 0 {
                self.reader.finished.store(true, Ordering::Release);
                self.reader.reports.disconnect();
            }
            let _ = ready.send(());
            let mut cancelled = false;
            while !self.reader.finished.load(Ordering::Acquire) {
                if self.reader.stopping.load(Ordering::Acquire) && !cancelled {
                    libusb_cancel_transfer(self.transfer);
                    cancelled = true;
                }
                libusb_handle_events_timeout(self.context.0, &mut Timeval(0, 50000));
            }
        }
    }
}
impl Drop for Pending {
    fn drop(&mut self) {
        unsafe { libusb_free_transfer(self.transfer) }
    }
}

pub struct HidDevice {
    handle: Handle,
    desc: Descriptor,
    interface: u16,
    output: u8,
    descriptor_size: usize,
    reader: Arc<Reader>,
    thread: Option<thread::JoinHandle<()>>,
    blocking: Cell<bool>,
}
impl Drop for HidDevice {
    fn drop(&mut self) {
        self.reader.stopping.store(true, Ordering::Release);
        if let Some(handle) = self.thread.take() {
            let _ = handle.join();
        }
    }
}
impl HidDevice {
    pub(super) fn open(path: &CStr) -> HidResult<Self> {
        scan(|p, desc, c, s, open| {
            if p.as_c_str() != path {
                return None;
            }
            let mut handle = open()?;
            if unsafe { libusb_claim_interface(handle.raw, s.number.into()) } != 0 {
                return None;
            }
            handle.claimed = Some(s.number);
            initialize_controller(handle.raw, desc.vendor, s, c);
            let mut input = 0;
            let mut output = 0;
            let mut packet = 0;
            // SAFETY: endpoint and extra arrays belong to this configuration.
            for i in 0..s.count {
                let ep = unsafe { &*s.endpoints.add(i as usize) };
                if ep.attrs & 3 != 3 {
                    continue;
                }
                if ep.address & 128 != 0 {
                    if input == 0 {
                        input = ep.address;
                        packet = ep.packet as usize;
                    }
                } else if output == 0 {
                    output = ep.address
                }
            }
            let descriptor_size = if s.len > 0 && !s.extra.is_null() {
                report_size(unsafe { std::slice::from_raw_parts(s.extra, s.len as usize) })
            } else {
                MAX_REPORT_DESCRIPTOR_SIZE
            };
            let reader = Arc::new(Reader {
                reports: Reports::new(packet),
                stopping: AtomicBool::new(false),
                finished: AtomicBool::new(false),
            });
            let transfer = unsafe { libusb_alloc_transfer(0) };
            if transfer.is_null() {
                return None;
            }
            let mut buffer = vec![0u8; packet].into_boxed_slice();
            // SAFETY: freshly allocated transfer, no iso packets. The callback
            // only borrows data owned by Pending.
            unsafe {
                transfer.write(Transfer {
                    handle: handle.raw,
                    flags: 0,
                    endpoint: input,
                    kind: 3,
                    timeout: 5000,
                    status: 0,
                    length: packet as i32,
                    actual: 0,
                    callback: Some(completed),
                    user_data: Arc::as_ptr(&reader).cast_mut().cast(),
                    buffer: buffer.as_mut_ptr(),
                    packets: 0,
                });
            }
            let pending = Pending {
                transfer,
                _buffer: buffer,
                reader: reader.clone(),
                context: handle.context.clone(),
            };
            let (tx, rx) = std::sync::mpsc::sync_channel(1);
            let thread = thread::Builder::new().spawn(move || pending.run(tx)).ok()?;
            rx.recv().ok()?;
            Some(Self {
                handle,
                desc,
                interface: s.number.into(),
                output,
                descriptor_size,
                reader,
                thread: Some(thread),
                blocking: Cell::new(true),
            })
        })?
        .ok_or_else(failure)
    }
    pub fn set_blocking_mode(&self, b: bool) -> HidResult<()> {
        self.blocking.set(b);
        Ok(())
    }
    pub fn read(&self, out: &mut [u8]) -> HidResult<usize> {
        self.read_timeout(out, if self.blocking.get() { -1 } else { 0 })
    }
    pub fn read_timeout(&self, out: &mut [u8], ms: i32) -> HidResult<usize> {
        self.reader.reports.read(out, ms)
    }
    fn set(&self, data: &[u8], kind: u16) -> HidResult<()> {
        let (id, body) = split_report(data)?;
        // USB class SET_REPORT. libusb only reads the buffer for an OUT transfer.
        let n = unsafe {
            libusb_control_transfer(
                self.handle.raw,
                0x21,
                9,
                kind | u16::from(id),
                self.interface,
                body.as_ptr().cast_mut(),
                body.len().try_into().map_err(|_| failure())?,
                1000,
            )
        };
        if n < 0 { Err(failure()) } else { Ok(()) }
    }
    pub fn write(&self, data: &[u8]) -> HidResult<usize> {
        if self.output == 0 {
            self.set(data, 0x200)?;
            return Ok(data.len());
        }
        let (id, body) = split_report(data)?;
        let mut n = 0;
        if unsafe {
            libusb_interrupt_transfer(
                self.handle.raw,
                self.output,
                body.as_ptr().cast_mut(),
                body.len().try_into().map_err(|_| failure())?,
                &mut n,
                1000,
            )
        } < 0
        {
            return Err(failure());
        }
        Ok(n as usize + usize::from(id == 0))
    }
    pub fn send_feature_report(&self, data: &[u8]) -> HidResult<()> {
        self.set(data, 0x300)
    }
    pub fn get_feature_report(&self, data: &mut [u8]) -> HidResult<usize> {
        let id = *data.first().ok_or(HidError::InvalidZeroSizeData)?;
        let start = usize::from(id == 0);
        let body = &mut data[start..];
        let n = unsafe {
            libusb_control_transfer(
                self.handle.raw,
                0xa1,
                1,
                0x300 | u16::from(id),
                self.interface,
                body.as_mut_ptr(),
                body.len().try_into().map_err(|_| failure())?,
                1000,
            )
        };
        if n < 0 {
            Err(failure())
        } else {
            Ok(n as usize + start)
        }
    }
    pub fn get_report_descriptor(&self, out: &mut [u8]) -> HidResult<usize> {
        let mut data = [0; MAX_REPORT_DESCRIPTOR_SIZE];
        let n = unsafe {
            libusb_control_transfer(
                self.handle.raw,
                0x81,
                6,
                0x2200,
                self.interface,
                data.as_mut_ptr(),
                self.descriptor_size as u16,
                5000,
            )
        };
        if n < 0 {
            return Err(failure());
        }
        let len = out.len().min(n as usize);
        out[..len].copy_from_slice(&data[..len]);
        Ok(len)
    }
    fn text(&self, index: u8) -> HidResult<Option<String>> {
        let s = string(self.handle.raw, index).ok_or_else(failure)?;
        Ok(Some(s.chars().take(127).collect()))
    }
    pub fn get_manufacturer_string(&self) -> HidResult<Option<String>> {
        self.text(self.desc.manufacturer)
    }
    pub fn get_product_string(&self) -> HidResult<Option<String>> {
        self.text(self.desc.name)
    }
    pub fn get_serial_number_string(&self) -> HidResult<Option<String>> {
        self.text(self.desc.serial)
    }
}
