//! Shared test infrastructure: fake HID devices and helpers.

use std::collections::VecDeque;
use std::sync::{Arc, Mutex};

use crate::controller::connection::{HidDevice, HidDeviceInfo, HidEnumerator};
use crate::controller::error::SmxError;
use crate::controller::protocol::{HID_REPORT_INPUT_STATE, PACKET_FLAG_DEVICE_INFO, SERIAL_SIZE};

// Re-exported for integration/replay tests that inspect raw HID writes.
pub use crate::controller::protocol::HID_REPORT_COMMAND;
pub use crate::controller::protocol::HID_REPORT_DATA;
pub use crate::controller::protocol::PACKET_FLAG_END_OF_COMMAND;
pub use crate::controller::protocol::PACKET_FLAG_HOST_CMD_FINISHED;
pub use crate::controller::protocol::PACKET_FLAG_START_OF_COMMAND;

/// Thread-safe fake HID device for testing.
/// Supports auto-responding to commands (for full-stack manager tests).
#[derive(Clone)]
pub struct FakeDevice {
    inner: Arc<Mutex<FakeDeviceInner>>,
}

struct FakeDeviceInner {
    read_queue: VecDeque<Vec<u8>>,
    writes: Vec<Vec<u8>>,
    fail_reads: bool,
    fail_writes: bool,
    capture_writes: bool,
    /// If set, auto-respond to 'G'/'g' commands with this config response.
    config_response: Option<Vec<Vec<u8>>>,
    /// If set, auto-respond to device info requests.
    device_info_response: Option<Vec<u8>>,
    /// If true, auto-ACK all non-config commands with HOST_CMD_FINISHED.
    auto_ack: bool,
}

impl Default for FakeDevice {
    fn default() -> Self {
        Self::new()
    }
}

impl FakeDevice {
    pub fn new() -> Self {
        Self {
            inner: Arc::new(Mutex::new(FakeDeviceInner {
                read_queue: VecDeque::new(),
                writes: Vec::new(),
                fail_reads: false,
                fail_writes: false,
                capture_writes: true,
                config_response: None,
                device_info_response: None,
                auto_ack: false,
            })),
        }
    }

    /// Create a device that auto-responds to device info and config requests.
    /// This is the standard setup for full-stack manager tests.
    pub fn new_auto(is_p2: bool, firmware: u16) -> Self {
        let dev = Self::new();
        let serial: [u8; SERIAL_SIZE] = if is_p2 {
            [
                0xB0, 0xB1, 0xB2, 0xB3, 0xB4, 0xB5, 0xB6, 0xB7, 0xB8, 0xB9, 0xBA, 0xBB, 0xBC, 0xBD,
                0xBE, 0xBF,
            ]
        } else {
            [
                0xA0, 0xA1, 0xA2, 0xA3, 0xA4, 0xA5, 0xA6, 0xA7, 0xA8, 0xA9, 0xAA, 0xAB, 0xAC, 0xAD,
                0xAE, 0xAF,
            ]
        };
        let info_pkt = make_device_info_packet(is_p2, firmware, &serial);
        let config_pkts = make_config_response_packets(firmware);

        let mut inner = dev.inner.lock().unwrap();
        inner.device_info_response = Some(info_pkt);
        inner.config_response = Some(config_pkts);
        inner.auto_ack = true;
        drop(inner);
        dev
    }

    /// Queue a raw HID packet to be returned by the next read.
    pub fn queue_read(&self, data: Vec<u8>) {
        self.inner.lock().unwrap().read_queue.push_back(data);
    }

    /// Get all writes that have been sent to this device.
    pub fn get_writes(&self) -> Vec<Vec<u8>> {
        self.inner.lock().unwrap().writes.clone()
    }

    /// Set whether reads should fail.
    pub fn set_fail_reads(&self, fail: bool) {
        self.inner.lock().unwrap().fail_reads = fail;
    }

    /// Set whether writes should fail.
    pub fn set_fail_writes(&self, fail: bool) {
        self.inner.lock().unwrap().fail_writes = fail;
    }

    /// Queue a Report 3 (input state) packet.
    pub fn queue_input_state(&self, state: u16) {
        let mut pkt = vec![0u8; 3];
        pkt[0] = HID_REPORT_INPUT_STATE;
        pkt[1] = (state & 0xFF) as u8;
        pkt[2] = (state >> 8) as u8;
        self.queue_read(pkt);
    }

    /// Queue a device info response.
    pub fn queue_device_info_response(
        &self,
        is_p2: bool,
        firmware: u16,
        serial: &[u8; SERIAL_SIZE],
    ) {
        let pkt = make_device_info_packet(is_p2, firmware, serial);
        // Wrap in Report 6 format.
        let payload_len = pkt.len();
        let mut report = vec![0u8; 3 + payload_len];
        report[0] = HID_REPORT_DATA;
        report[1] = PACKET_FLAG_DEVICE_INFO;
        report[2] = payload_len as u8;
        report[3..].copy_from_slice(&pkt);
        self.queue_read(report);
    }

    /// Queue a Report 6 response with given flags and payload.
    pub fn queue_report6(&self, flags: u8, payload: &[u8]) {
        let mut pkt = vec![0u8; 3 + payload.len()];
        pkt[0] = HID_REPORT_DATA;
        pkt[1] = flags;
        pkt[2] = payload.len() as u8;
        pkt[3..].copy_from_slice(payload);
        self.queue_read(pkt);
    }
}

impl HidDevice for FakeDevice {
    fn read(&self, buf: &mut [u8]) -> Result<usize, SmxError> {
        let mut inner = self.inner.lock().unwrap();
        if inner.fail_reads {
            return Err(SmxError::InvalidPacket);
        }
        match inner.read_queue.pop_front() {
            Some(data) => {
                let len = data.len().min(buf.len());
                buf[..len].copy_from_slice(&data[..len]);
                Ok(len)
            }
            None => Ok(0),
        }
    }

    // Mirror deadlib-hid's read_timeout: return queued data immediately, otherwise
    // wait (so a manager's per-pad poll thread parks instead of busy-spinning on
    // this fake). The wait is capped at 1ms because a real pad streams an input
    // report every ~1ms USB frame, so the real poll thread wakes that often and
    // drains command/config responses within a frame. Sleeping the full timeout
    // here would model a device far less responsive than any real one and starve
    // tests that expect prompt response turnaround.
    fn read_timeout(&self, buf: &mut [u8], timeout_ms: i32) -> Result<usize, SmxError> {
        let n = self.read(buf)?;
        if n == 0 && timeout_ms > 0 {
            std::thread::sleep(std::time::Duration::from_millis((timeout_ms as u64).min(1)));
        }
        Ok(n)
    }

    fn write(&self, buf: &[u8]) -> Result<usize, SmxError> {
        let mut inner = self.inner.lock().unwrap();
        if inner.fail_writes {
            return Err(SmxError::InvalidPacket);
        }
        if inner.capture_writes {
            inner.writes.push(buf.to_vec());
        }

        // Auto-respond logic (for full-stack tests).
        if buf.len() >= 4 && buf[0] == HID_REPORT_COMMAND {
            let flags = buf[1];

            // Device info request.
            if flags & PACKET_FLAG_DEVICE_INFO != 0 {
                if let Some(ref info_pkt) = inner.device_info_response {
                    let payload_len = info_pkt.len();
                    let mut report = vec![0u8; 3 + payload_len];
                    report[0] = HID_REPORT_DATA;
                    report[1] = PACKET_FLAG_DEVICE_INFO;
                    report[2] = payload_len as u8;
                    report[3..].copy_from_slice(info_pkt);
                    inner.read_queue.push_back(report);
                }
                return Ok(buf.len());
            }

            // Regular command — check payload.
            if buf[2] >= 1 {
                let cmd_byte = buf[3];
                if (cmd_byte == b'G' || cmd_byte == b'g') && inner.config_response.is_some() {
                    let pkts = inner.config_response.clone().unwrap();
                    for pkt in pkts {
                        inner.read_queue.push_back(pkt);
                    }
                } else if inner.auto_ack {
                    // ACK with HOST_CMD_FINISHED.
                    let ack = vec![HID_REPORT_DATA, PACKET_FLAG_HOST_CMD_FINISHED, 0];
                    inner.read_queue.push_back(ack);
                }
            }
        }

        Ok(buf.len())
    }
}

/// Fake HID enumerator for testing.
pub struct FakeEnumerator {
    devices: Vec<(String, FakeDevice)>,
}

impl FakeEnumerator {
    pub fn new(devices: Vec<(String, FakeDevice)>) -> Self {
        Self { devices }
    }
}

impl HidEnumerator for FakeEnumerator {
    fn enumerate(&self, _vid: u16, _pid: u16) -> Vec<HidDeviceInfo> {
        self.devices
            .iter()
            .map(|(path, _)| HidDeviceInfo {
                path: path.clone(),
                product: "StepManiaX".to_string(),
            })
            .collect()
    }

    fn open(&self, path: &str) -> Result<Box<dyn HidDevice>, SmxError> {
        for (p, dev) in &self.devices {
            if p == path {
                return Ok(Box::new(dev.clone()));
            }
        }
        Err(SmxError::NotConnected)
    }
}

// ─── Packet Building Helpers ─────────────────────────────────────────────────

/// Build raw device info payload (23 bytes matching DataInfoPacket).
fn make_device_info_packet(is_p2: bool, firmware: u16, serial: &[u8; SERIAL_SIZE]) -> Vec<u8> {
    let mut payload = vec![0u8; 23];
    payload[0] = 0; // cmd
    payload[1] = 23; // packet_size
    payload[2] = if is_p2 { b'1' } else { b'0' };
    payload[3] = 0; // unused
    payload[4..4 + SERIAL_SIZE].copy_from_slice(serial);
    let fw_bytes = firmware.to_le_bytes();
    payload[20] = fw_bytes[0];
    payload[21] = fw_bytes[1];
    payload[22] = 0; // unused
    payload
}

/// Build config response packets for auto-response.
/// Produces properly-sized packets (max 64 bytes each, matching real HID behavior).
fn make_config_response_packets(firmware: u16) -> Vec<Vec<u8>> {
    let cmd_byte = if firmware >= 5 { b'G' } else { b'g' };
    // Use a minimal config size that fits in a single HID packet payload.
    // Real configs are 250 bytes and would be fragmented, but for testing
    // we use a small config that proves the handshake works.
    let config_size: u8 = 40;

    let mut payload = Vec::with_capacity(2 + config_size as usize);
    payload.push(cmd_byte);
    payload.push(config_size);
    payload.resize(2 + config_size as usize, 0);
    // Set master_version (offset 2 = first byte of config data) to firmware version.
    payload[2] = firmware.min(255) as u8;

    // Single packet that fits within HID_MAX_PAYLOAD_SIZE (61 bytes).
    let mut pkt = vec![0u8; 3 + payload.len()];
    pkt[0] = HID_REPORT_DATA;
    pkt[1] =
        PACKET_FLAG_START_OF_COMMAND | PACKET_FLAG_END_OF_COMMAND | PACKET_FLAG_HOST_CMD_FINISHED;
    pkt[2] = payload.len() as u8;
    pkt[3..].copy_from_slice(&payload);
    vec![pkt]
}

// ─── .smxhid Capture File Parsing ────────────────────────────────────────────

/// A single record from a .smxhid capture file.
#[derive(Clone, Debug)]
pub struct HidCaptureRecord {
    pub record_type: u8, // b'R' or b'W'
    pub timestamp_us: u64,
    pub data: Vec<u8>,
}

const HID_CAPTURE_MAGIC: &[u8; 7] = b"SMXHID\x01";

/// Load all records from a .smxhid capture file.
pub fn load_hid_capture(path: &std::path::Path) -> Vec<HidCaptureRecord> {
    use std::io::Read;
    let mut file = match std::fs::File::open(path) {
        Ok(f) => f,
        Err(_) => return Vec::new(),
    };

    let mut magic = [0u8; 7];
    if file.read_exact(&mut magic).is_err() || &magic != HID_CAPTURE_MAGIC {
        return Vec::new();
    }

    let mut records = Vec::new();
    loop {
        let mut type_buf = [0u8; 1];
        if file.read_exact(&mut type_buf).is_err() {
            break;
        }
        let mut ts_buf = [0u8; 8];
        if file.read_exact(&mut ts_buf).is_err() {
            break;
        }
        let mut size_buf = [0u8; 2];
        if file.read_exact(&mut size_buf).is_err() {
            break;
        }
        let size = u16::from_le_bytes(size_buf) as usize;
        let mut data = vec![0u8; size];
        if file.read_exact(&mut data).is_err() {
            break;
        }
        records.push(HidCaptureRecord {
            record_type: type_buf[0],
            timestamp_us: u64::from_le_bytes(ts_buf),
            data,
        });
    }
    records
}

/// Replay HID device that feeds captured traffic back through the controller.
///
/// Reads are gated by writes: reads recorded between write N-1 and write N
/// become available only after N writes have occurred. Reads before the first
/// write are available immediately.
#[derive(Clone)]
pub struct ReplayDevice {
    inner: Arc<Mutex<ReplayDeviceInner>>,
}

struct ReplayDeviceInner {
    /// read_batches[i] = reads available after i writes have occurred.
    read_batches: Vec<VecDeque<Vec<u8>>>,
    write_count: usize,
    actual_writes: Vec<Vec<u8>>,
    expected_writes: Vec<Vec<u8>>,
}

impl ReplayDevice {
    /// Create a replay device from a capture file path.
    pub fn from_file(path: &std::path::Path) -> Self {
        let records = load_hid_capture(path);
        Self::from_records(&records)
    }

    /// Create a replay device from pre-loaded records.
    pub fn from_records(records: &[HidCaptureRecord]) -> Self {
        let mut read_batches: Vec<VecDeque<Vec<u8>>> = vec![VecDeque::new()];
        let mut expected_writes = Vec::new();

        for rec in records {
            match rec.record_type {
                b'R' => {
                    read_batches.last_mut().unwrap().push_back(rec.data.clone());
                }
                b'W' => {
                    expected_writes.push(rec.data.clone());
                    read_batches.push(VecDeque::new());
                }
                _ => {}
            }
        }

        Self {
            inner: Arc::new(Mutex::new(ReplayDeviceInner {
                read_batches,
                write_count: 0,
                actual_writes: Vec::new(),
                expected_writes,
            })),
        }
    }

    /// Get all writes that were sent to this device.
    pub fn get_actual_writes(&self) -> Vec<Vec<u8>> {
        self.inner.lock().unwrap().actual_writes.clone()
    }

    /// Get the expected writes from the capture file.
    pub fn get_expected_writes(&self) -> Vec<Vec<u8>> {
        self.inner.lock().unwrap().expected_writes.clone()
    }
}

impl HidDevice for ReplayDevice {
    fn read(&self, buf: &mut [u8]) -> Result<usize, SmxError> {
        let mut inner = self.inner.lock().unwrap();
        // Return reads from all batches up to current write count.
        for i in 0..=inner.write_count {
            if i >= inner.read_batches.len() {
                break;
            }
            if let Some(pkt) = inner.read_batches[i].pop_front() {
                let len = pkt.len().min(buf.len());
                buf[..len].copy_from_slice(&pkt[..len]);
                return Ok(len);
            }
        }
        Ok(0)
    }

    // Reads are write-gated, but mirror deadlib-hid's blocking semantics so a per-pad
    // poll thread parks (instead of busy-spinning) while no read is yet available.
    // Capped at 1ms for the same reason as FakeDevice: a real pad streams a report
    // each ~1ms USB frame, so the poll thread wakes about that often.
    fn read_timeout(&self, buf: &mut [u8], timeout_ms: i32) -> Result<usize, SmxError> {
        let n = self.read(buf)?;
        if n == 0 && timeout_ms > 0 {
            std::thread::sleep(std::time::Duration::from_millis((timeout_ms as u64).min(1)));
        }
        Ok(n)
    }

    fn write(&self, buf: &[u8]) -> Result<usize, SmxError> {
        let mut inner = self.inner.lock().unwrap();
        inner.actual_writes.push(buf.to_vec());
        inner.write_count += 1;
        Ok(buf.len())
    }
}

/// Replay-based enumerator that serves ReplayDevices from capture files.
pub struct ReplayEnumerator {
    devices: Vec<(String, ReplayDevice)>,
}

impl ReplayEnumerator {
    /// Create from a directory containing device_0.smxhid, device_1.smxhid, etc.
    pub fn from_capture_dir(dir: &std::path::Path) -> Self {
        let mut devices = Vec::new();
        for i in 0..2 {
            let path = dir.join(format!("device_{i}.smxhid"));
            if path.exists() {
                let dev = ReplayDevice::from_file(&path);
                devices.push((format!("/dev/smx_replay_{i}"), dev));
            }
        }
        Self { devices }
    }
}

impl HidEnumerator for ReplayEnumerator {
    fn enumerate(&self, _vid: u16, _pid: u16) -> Vec<HidDeviceInfo> {
        self.devices
            .iter()
            .map(|(path, _)| HidDeviceInfo {
                path: path.clone(),
                product: "StepManiaX".to_string(),
            })
            .collect()
    }

    fn open(&self, path: &str) -> Result<Box<dyn HidDevice>, SmxError> {
        for (p, dev) in &self.devices {
            if p == path {
                return Ok(Box::new(dev.clone()));
            }
        }
        Err(SmxError::NotConnected)
    }
}

#[test]
fn separate_handles_record_and_replay_one_ordered_stream() {
    use super::recorder::RecordingEnumerator;
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let dir = std::env::temp_dir().join(format!("smx-{}-{stamp}", std::process::id()));
    std::fs::create_dir(&dir).unwrap();
    let fake = FakeDevice::default();
    let source = FakeEnumerator::new(vec![("pad".into(), fake.clone())]);
    let command = [HID_REPORT_COMMAND, 5, 1, b'x'];
    let mut buffer = [0; 64];
    {
        let recorder = RecordingEnumerator::new(Box::new(source), &dir, false);
        let reader = recorder.open("pad").unwrap();
        let writer = recorder.open("pad").unwrap();
        assert_eq!(writer.write(&command).unwrap(), command.len());
        fake.queue_input_state(0x101);
        assert_eq!(reader.read_timeout(&mut buffer, 1).unwrap(), 3);
    }
    let file = dir.join("device_0.smxhid");
    let records = load_hid_capture(&file);
    let replay = ReplayEnumerator::from_capture_dir(&dir);
    std::fs::remove_file(file).unwrap();
    std::fs::remove_dir(dir).unwrap();
    assert_eq!(records.len(), 2);
    assert_eq!(records[0].record_type, b'W');
    assert_eq!(records[0].data, command);
    assert_eq!(records[1].record_type, b'R');
    assert_eq!(records[1].data, [HID_REPORT_INPUT_STATE, 1, 1]);
    assert!(records[0].timestamp_us <= records[1].timestamp_us);
    let (path, device) = &replay.devices[0];
    let reader = replay.open(path).unwrap();
    let writer = replay.open(path).unwrap();
    assert_eq!(reader.read(&mut buffer).unwrap(), 0);
    writer.write(&command).unwrap();
    assert_eq!(device.get_actual_writes(), device.get_expected_writes());
    buffer.fill(0);
    assert_eq!(reader.read(&mut buffer).unwrap(), 3);
    assert_eq!(&buffer[..3], records[1].data);
    assert_eq!(reader.read(&mut buffer).unwrap(), 0);
}
