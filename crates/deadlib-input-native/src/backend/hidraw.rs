use super::devd::{DevdEvent, DevdWatch};
use super::hid_controller::{
    ReportSpec, parse_reports, process_known_report, process_matching_report,
};
use super::hid_report_cache::{HidReportRoute, required_report_buffer_len};
use super::poll_registration;
use super::{BackendHost, GpSystemEvent, PadBackend, PadOrderBackend, uuid_from_bytes};
use crate::backend::unix_abi as sys;
use deadlib_log::{debug, warn};
use deadlib_platform::input::{PadEvent, PadId};
use std::collections::HashMap;
use std::ffi::c_void;
use std::fs;
use std::os::fd::AsRawFd;

const POLLIN: i16 = 0x0001;
const POLLERR: i16 = 0x0008;
const POLLHUP: i16 = 0x0010;
const POLLNVAL: i16 = 0x0020;
const HID_MAX_DESCRIPTOR_SIZE: usize = 4096;

const IOC_NRBITS: u32 = 8;
const IOC_TYPEBITS: u32 = 8;
const IOC_SIZEBITS: u32 = 14;
const IOC_NRSHIFT: u32 = 0;
const IOC_TYPESHIFT: u32 = IOC_NRSHIFT + IOC_NRBITS;
const IOC_SIZESHIFT: u32 = IOC_TYPESHIFT + IOC_TYPEBITS;
const IOC_DIRSHIFT: u32 = IOC_SIZESHIFT + IOC_SIZEBITS;
const IOC_READ: u32 = 2;

#[repr(C)]
#[derive(Clone, Copy)]
struct PollFd {
    fd: i32,
    events: i16,
    revents: i16,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct HidrawReportDescriptor {
    size: u32,
    value: [u8; HID_MAX_DESCRIPTOR_SIZE],
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct HidrawDevInfo {
    bustype: u32,
    vendor: u16,
    product: u16,
}

// SAFETY: These are direct libc FFI declarations. Callers must pass valid poll arrays, file
// descriptors, and writable/readable buffers matching the requested byte counts.
unsafe extern "C" {
    fn poll(fds: *mut PollFd, nfds: usize, timeout: i32) -> i32;
    fn read(fd: i32, buf: *mut c_void, count: usize) -> isize;
}

const fn ioc(dir: u32, type_: u32, nr: u32, size: u32) -> sys::Request {
    ((dir << IOC_DIRSHIFT)
        | (type_ << IOC_TYPESHIFT)
        | (nr << IOC_NRSHIFT)
        | (size << IOC_SIZESHIFT)) as sys::Request
}

const fn ior(type_: u8, nr: u8, size: usize) -> sys::Request {
    ioc(IOC_READ, type_ as u32, nr as u32, size as u32)
}

const HIDIOCGRDESCSIZE: sys::Request = ior(b'H', 0x01, std::mem::size_of::<std::ffi::c_int>());
const HIDIOCGRDESC: sys::Request = ior(b'H', 0x02, std::mem::size_of::<HidrawReportDescriptor>());
const HIDIOCGRAWINFO: sys::Request = ior(b'H', 0x03, std::mem::size_of::<HidrawDevInfo>());

#[inline(always)]
const fn hidiocgrawname(len: usize) -> sys::Request {
    ior(b'H', 0x04, len)
}

#[inline(always)]
const fn hidiocgrawuniq(len: usize) -> sys::Request {
    ior(b'H', 0x08, len)
}

struct Dev {
    id: PadId,
    uuid: [u8; 16],
    name: String,
    path: String,
    file: std::fs::File,
    max_report_len: usize,
    reports: Vec<ReportSpec>,
    report_route: HidReportRoute,
}

/// A validated controller node that has been opened and identified but not yet
/// assigned a `PadId`. Building this first lets `add_dev_if_new` allocate a
/// persisted pad slot only after confirming the node is a usable controller.
struct PendingDev {
    uuid: [u8; 16],
    name: String,
    vendor_id: Option<u16>,
    product_id: Option<u16>,
    file: std::fs::File,
    max_report_len: usize,
    reports: Vec<ReportSpec>,
    report_route: HidReportRoute,
}

fn raw_device_name(file: &std::fs::File) -> Option<String> {
    let mut buf = [0u8; 256];
    // SAFETY: `file` is an open hidraw device, and `buf` is writable stack
    // storage for the kernel to fill with the NUL-terminated device name.
    let rc = unsafe {
        sys::ioctl(
            file.as_raw_fd(),
            hidiocgrawname(buf.len()),
            buf.as_mut_ptr(),
        )
    };
    if rc < 0 {
        return None;
    }
    let len = buf.iter().position(|b| *b == 0).unwrap_or(buf.len());
    std::str::from_utf8(&buf[..len]).ok().map(str::to_owned)
}

/// Reads the hidraw serial string (HIDIOCGRAWUNIQ), returning `None` on ioctl
/// failure or when the value is empty/whitespace.
fn raw_device_uniq(file: &std::fs::File) -> Option<String> {
    let mut buf = [0u8; 256];
    // SAFETY: `file` is an open hidraw device, and `buf` is writable stack
    // storage for the kernel to fill with the NUL-terminated serial string.
    let rc = unsafe {
        sys::ioctl(
            file.as_raw_fd(),
            hidiocgrawuniq(buf.len()),
            buf.as_mut_ptr(),
        )
    };
    if rc < 0 {
        return None;
    }
    let len = buf.iter().position(|b| *b == 0).unwrap_or(buf.len());
    let value = std::str::from_utf8(&buf[..len]).ok()?.trim();
    (!value.is_empty()).then(|| value.to_owned())
}

/// Derives a stable pad identity, preferring the hardware serial so the pad
/// keeps its `PadId` across reboots and re-plugging into a different USB port.
/// Falls back to model identity, then the device-node path as a last resort.
///
/// NOTE: FreeBSD's HIDIOCGRAWPHYS often reports the device-node name
/// (e.g. "hidraw0") rather than a USB topology string, so it is deliberately
/// not used here — it would be no more stable than the path.
fn stable_uuid(
    file: &std::fs::File,
    vendor_id: Option<u16>,
    product_id: Option<u16>,
    raw_name: &str,
    path: &str,
) -> [u8; 16] {
    let key = if let Some(uniq) = raw_device_uniq(file) {
        format!("freebsd-hidraw:uniq:{uniq}")
    } else if vendor_id.is_some() || product_id.is_some() || !raw_name.is_empty() {
        format!(
            "freebsd-hidraw:name:{raw_name}|vid:{:04x}|pid:{:04x}",
            vendor_id.unwrap_or(0),
            product_id.unwrap_or(0),
        )
    } else {
        format!("freebsd-hidraw:path:{path}")
    };
    uuid_from_bytes(key.as_bytes())
}

fn raw_device_info(file: &std::fs::File) -> (Option<u16>, Option<u16>) {
    let mut info = HidrawDevInfo::default();
    // SAFETY: `file` is an open hidraw device, and `info` is writable stack
    // storage for the kernel to fill.
    let rc = unsafe { sys::ioctl(file.as_raw_fd(), HIDIOCGRAWINFO, &mut info) };
    if rc < 0 {
        return (None, None);
    }
    (Some(info.vendor), Some(info.product))
}

fn raw_report_descriptor(file: &std::fs::File) -> Result<Vec<u8>, String> {
    let mut size: std::ffi::c_int = 0;
    // SAFETY: `file` is an open hidraw device, and `size` is writable stack
    // storage for the kernel to fill with the descriptor length.
    let rc = unsafe { sys::ioctl(file.as_raw_fd(), HIDIOCGRDESCSIZE, &mut size) };
    if rc < 0 {
        return Err("HIDIOCGRDESCSIZE failed".to_owned());
    }
    if size <= 0 {
        return Err("hidraw descriptor size was zero".to_owned());
    }
    let size = (size as usize).min(HID_MAX_DESCRIPTOR_SIZE);
    let mut desc = HidrawReportDescriptor {
        size: size as u32,
        value: [0; HID_MAX_DESCRIPTOR_SIZE],
    };
    // SAFETY: `desc` is fully initialized and writable, and `file` is an open
    // hidraw device that understands `HIDIOCGRDESC`.
    let rc = unsafe { sys::ioctl(file.as_raw_fd(), HIDIOCGRDESC, &mut desc) };
    if rc < 0 {
        return Err("HIDIOCGRDESC failed".to_owned());
    }
    Ok(desc.value[..(desc.size as usize).min(HID_MAX_DESCRIPTOR_SIZE)].to_vec())
}

#[inline(always)]
fn is_hidraw_path(path: &str) -> bool {
    path.rsplit('/')
        .next()
        .is_some_and(|name| name.starts_with("hidraw"))
}

#[inline(always)]
fn is_uhid_path(path: &str) -> bool {
    path.rsplit('/')
        .next()
        .is_some_and(|name| name.starts_with("uhid"))
}

fn scan_dev_paths(match_path: impl Fn(&str) -> bool) -> Vec<String> {
    let mut out = Vec::new();
    let Ok(entries) = fs::read_dir("/dev") else {
        return out;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let path = path.to_string_lossy().to_string();
        if match_path(&path) {
            out.push(path);
        }
    }
    out.sort_unstable();
    out
}

fn scan_hidraw_paths() -> Vec<String> {
    scan_dev_paths(is_hidraw_path)
}

fn scan_uhid_paths() -> Vec<String> {
    scan_dev_paths(is_uhid_path)
}

fn startup_error(hidraw_count: usize) -> String {
    if hidraw_count != 0 {
        return format!(
            "found {hidraw_count} /dev/hidraw* nodes, but none exposed usable controller reports"
        );
    }
    let uhid_count = scan_uhid_paths().len();
    if uhid_count != 0 {
        return format!(
            "no /dev/hidraw* nodes found (saw {uhid_count} /dev/uhid* nodes; current backend only scans hidraw)"
        );
    }
    "no /dev/hidraw* nodes found".to_owned()
}

fn probe_dev(path: &str) -> Option<PendingDev> {
    let file = match std::fs::File::open(path) {
        Ok(file) => file,
        Err(err) => {
            warn!("freebsd hidraw could not open '{path}': {err}");
            return None;
        }
    };
    let desc = match raw_report_descriptor(&file) {
        Ok(desc) => desc,
        Err(err) => {
            debug!("freebsd hidraw '{path}' skipped: {err}");
            return None;
        }
    };
    let reports = match parse_reports(&desc) {
        Ok(reports) => reports,
        Err(err) => {
            debug!("freebsd hidraw '{path}' descriptor parse failed: {err:?}");
            return None;
        }
    };
    if reports.is_empty() {
        debug!("freebsd hidraw '{path}' has no controller-class input reports");
        return None;
    }
    let max_report_len = reports
        .iter()
        .map(|report| report.payload_bytes + usize::from(report.report_id.is_some()))
        .max()
        .unwrap_or(0);
    if max_report_len == 0 {
        return None;
    }
    let report_route = HidReportRoute::new(reports.iter().map(|report| report.report_id));
    let (vendor_id, product_id) = raw_device_info(&file);
    let raw_name = raw_device_name(&file).unwrap_or_else(|| path.to_owned());
    let uuid = stable_uuid(&file, vendor_id, product_id, &raw_name, path);
    let name = format!("hidraw:{raw_name}");
    Some(PendingDev {
        uuid,
        name,
        vendor_id,
        product_id,
        file,
        max_report_len,
        reports,
        report_route,
    })
}

fn add_dev_if_new(
    path: String,
    devs: &mut Vec<Dev>,
    id_by_uuid: &mut HashMap<[u8; 16], PadId>,
    initial: bool,
    emit_sys: &mut impl FnMut(GpSystemEvent),
    host: BackendHost,
) {
    if !is_hidraw_path(&path) || devs.iter().any(|dev| dev.path == path) {
        return;
    }
    // Validate the node is a usable controller BEFORE allocating a persisted
    // pad slot, so non-pad hidraw nodes (keyboards, mice, ...) never consume a
    // PadId in the saved order.
    let Some(pending) = probe_dev(&path) else {
        return;
    };
    if host.device_claimed(pending.vendor_id, pending.product_id) {
        debug!(
            "hidraw: ignoring pad (vid={:04x?} pid={:04x?}); claimed by another input provider",
            pending.vendor_id, pending.product_id
        );
        return;
    }
    let existing_id = id_by_uuid.get(&pending.uuid).copied();
    // Stable, persisted slot so this pad keeps the same PadId across launches.
    let id =
        existing_id.unwrap_or_else(|| host.pad_id_for_uuid(PadOrderBackend::Hidraw, pending.uuid));
    emit_sys(GpSystemEvent::Connected {
        name: pending.name.clone(),
        id,
        vendor_id: pending.vendor_id,
        product_id: pending.product_id,
        backend: PadBackend::FreeBsdHidraw,
        initial,
    });
    if existing_id.is_none() {
        id_by_uuid.insert(pending.uuid, id);
    }
    devs.push(Dev {
        id,
        uuid: pending.uuid,
        name: pending.name,
        path,
        file: pending.file,
        max_report_len: pending.max_report_len,
        reports: pending.reports,
        report_route: pending.report_route,
    });
}

fn remove_dev_by_path(path: &str, devs: &mut Vec<Dev>, emit_sys: &mut impl FnMut(GpSystemEvent)) {
    if let Some(idx) = devs.iter().position(|dev| dev.path == path) {
        let dev = devs.swap_remove(idx);
        emit_sys(GpSystemEvent::Disconnected {
            name: dev.name,
            id: dev.id,
            backend: PadBackend::FreeBsdHidraw,
            initial: false,
        });
    }
}

pub fn run(
    emit_pad: &mut impl FnMut(PadEvent),
    emit_sys: &mut impl FnMut(GpSystemEvent),
    host: BackendHost,
) -> Result<(), String> {
    let watch = DevdWatch::new();
    let mut devs = Vec::new();
    let mut id_by_uuid: HashMap<[u8; 16], PadId> = HashMap::new();
    let hidraw_paths = scan_hidraw_paths();
    let hidraw_count = hidraw_paths.len();
    for path in hidraw_paths {
        add_dev_if_new(path, &mut devs, &mut id_by_uuid, true, emit_sys, host);
    }
    if devs.is_empty() {
        let _ = watch;
        return Err(startup_error(hidraw_count));
    }
    emit_sys(GpSystemEvent::StartupComplete);
    let mut pollfds = Vec::with_capacity(9);
    let mut buf = vec![0u8; required_report_buffer_len(devs.iter().map(|dev| dev.max_report_len))];
    let mut hotplug = Vec::with_capacity(16);
    let mut remove = Vec::with_capacity(16);
    // `poll` refreshes `revents`; the registered descriptors and offset stay
    // valid until devd changes the watched topology.
    let watch_pollfd = watch.as_ref().map(|watch| PollFd {
        fd: watch.fd(),
        events: POLLIN,
        revents: 0,
    });
    let mut watch_offset = poll_registration::rebuild(
        watch_pollfd,
        devs.iter().map(|dev| dev.file.as_raw_fd()),
        std::iter::empty(),
        &mut pollfds,
        |fd| PollFd {
            fd,
            events: POLLIN,
            revents: 0,
        },
    )
    .0;

    loop {
        hotplug.clear();
        remove.clear();
        let poll_ptr = if pollfds.is_empty() {
            std::ptr::null_mut()
        } else {
            pollfds.as_mut_ptr()
        };
        // SAFETY: `poll_ptr` is either null for an empty set or points to the
        // first element of `pollfds`, which remains allocated and unchanged for the
        // duration of the call.
        let rc = unsafe { poll(poll_ptr, pollfds.len(), -1) };
        if rc < 0 {
            continue;
        }

        if watch_offset == 1 {
            let revents = pollfds[0].revents;
            if (revents & (POLLERR | POLLHUP | POLLNVAL)) != 0 {
                warn!("freebsd hidraw devd watcher reported poll error");
            }
            if (revents & POLLIN) != 0
                && let Some(watch) = &watch
            {
                watch.collect_events(&mut hotplug);
            }
        }

        for idx in 0..devs.len() {
            let revents = pollfds[idx + watch_offset].revents;
            if (revents & (POLLERR | POLLHUP | POLLNVAL)) != 0 {
                remove.push(idx);
                continue;
            }
            if (revents & POLLIN) == 0 {
                continue;
            }
            let dev = &mut devs[idx];
            debug_assert!(dev.max_report_len <= buf.len());
            // SAFETY: `buf` is a writable byte buffer with at least
            // `dev.max_report_len` bytes because it is sized after every topology
            // change, and the fd came from the matching open hidraw device.
            let n = unsafe {
                read(
                    pollfds[idx + watch_offset].fd,
                    buf.as_mut_ptr().cast::<c_void>(),
                    dev.max_report_len,
                )
            };
            if n <= 0 {
                remove.push(idx);
                continue;
            }
            let len = n as usize;
            let id = dev.id;
            let uuid = dev.uuid;
            let handled = if dev.report_route.needs_fallback() {
                dev.reports.iter_mut().any(|report| {
                    process_matching_report((id, uuid, host), (&buf, len), emit_pad, report)
                })
            } else {
                dev.report_route
                    .direct_index(buf.first().copied())
                    .is_some_and(|index| {
                        process_known_report(
                            (id, uuid, host),
                            (&buf, len),
                            emit_pad,
                            &mut dev.reports[index],
                        )
                    })
            };
            if !handled {
                debug!(
                    "freebsd hidraw '{}' received unsupported report size/id",
                    dev.name
                );
            }
        }

        let topology_changed = !hotplug.is_empty() || !remove.is_empty();
        // Polling appends each device index at most once, in ascending order.
        for &idx in remove.iter().rev() {
            let dev = devs.swap_remove(idx);
            emit_sys(GpSystemEvent::Disconnected {
                name: dev.name,
                id: dev.id,
                backend: PadBackend::FreeBsdHidraw,
                initial: false,
            });
        }
        for event in hotplug.drain(..) {
            match event {
                DevdEvent::Create(path) => {
                    add_dev_if_new(path, &mut devs, &mut id_by_uuid, false, emit_sys, host)
                }
                DevdEvent::Destroy(path) => remove_dev_by_path(&path, &mut devs, emit_sys),
            }
        }
        if topology_changed {
            let required_len =
                required_report_buffer_len(devs.iter().map(|dev| dev.max_report_len));
            if required_len > buf.len() {
                buf.resize(required_len, 0);
            }
            watch_offset = poll_registration::rebuild(
                watch_pollfd,
                devs.iter().map(|dev| dev.file.as_raw_fd()),
                std::iter::empty(),
                &mut pollfds,
                |fd| PollFd {
                    fd,
                    events: POLLIN,
                    revents: 0,
                },
            )
            .0;
        }
    }
}
