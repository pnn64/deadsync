use std::sync::Arc;
use std::time::Instant;

use crate::controller::config::SmxConfig;
use crate::controller::connection::CommandHandle;
use crate::controller::protocol::{
    CONFIG_WRITE_RATE_LIMIT_SECONDS, NUM_PANELS, SENSOR_TEST_REQUEST_INTERVAL_SECONDS,
    SENSOR_TEST_TIMEOUT_SECONDS,
};

/// Sensor test modes for reading raw/calibrated sensor values.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum SensorTestMode {
    Off = 0,
    UncalibratedValues = b'0',
    CalibratedValues = b'1',
    Noise = b'2',
    Tare = b'3',
}

/// Callback reason flags for device state changes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UpdateReason {
    Updated,
    InputState,
    Connected,
    Disconnected,
    ConfigUpdated,
    SensorTestData,
}

/// Event emitted by the controller with all relevant data attached.
/// The callback receives this directly — no need to call back into the manager.
#[derive(Clone, Debug)]
pub enum SmxEvent {
    Connected { pad: usize, info: SmxInfo },
    Disconnected { pad: usize },
    InputState { pad: usize, state: u16 },
    ConfigUpdated { pad: usize },
    SensorTestData { pad: usize, data: SensorTestData },
}

/// Public device info (equivalent to C++ SMXInfo).
#[derive(Clone, Debug, Default)]
pub struct SmxInfo {
    pub connected: bool,
    pub is_player2: bool,
    pub has_serial_number: bool,
    pub serial: String,
    pub firmware_version: u16,
}

/// Sensor test mode data returned per device.
#[derive(Clone, Debug, Default)]
pub struct SensorTestData {
    pub have_data_from_panel: [bool; NUM_PANELS],
    pub sensor_level: [[i16; 4]; NUM_PANELS],
    pub bad_sensor_input: [[bool; 4]; NUM_PANELS],
    pub dip_switch_per_panel: [u8; NUM_PANELS],
    pub bad_jumper: [[bool; 4]; NUM_PANELS],
}

/// High-level per-controller state and logic.
pub struct SmxDevice {
    pad_index: Arc<std::sync::atomic::AtomicUsize>,
    update_callback: Option<Box<dyn Fn(SmxEvent) + Send>>,
    connection: Option<CommandHandle>,

    // Config state.
    config: SmxConfig,
    wanted_config: SmxConfig,
    raw_old_config: Vec<u8>,
    have_config: bool,
    send_config: bool,
    sending_config: bool,
    delay_config_until: Option<Instant>,

    // Sensor test state.
    sensor_test_mode: SensorTestMode,
    waiting_for_sensor_response: SensorTestMode,
    sensor_request_sent_at: Option<Instant>,
    sensor_test_data: SensorTestData,
    have_sensor_test_data: bool,
}

impl SmxDevice {
    pub fn new(pad_index: usize) -> Self {
        Self {
            pad_index: Arc::new(std::sync::atomic::AtomicUsize::new(pad_index)),
            update_callback: None,
            connection: None,
            config: SmxConfig::default(),
            wanted_config: SmxConfig::default(),
            raw_old_config: Vec::new(),
            have_config: false,
            send_config: false,
            sending_config: false,
            delay_config_until: None,
            sensor_test_mode: SensorTestMode::Off,
            waiting_for_sensor_response: SensorTestMode::Off,
            sensor_request_sent_at: None,
            sensor_test_data: SensorTestData::default(),
            have_sensor_test_data: false,
        }
    }

    pub fn set_update_callback(&mut self, cb: Box<dyn Fn(SmxEvent) + Send>) {
        self.update_callback = Some(cb);
    }

    pub fn set_pad_index(&self, index: usize) {
        self.pad_index
            .store(index, std::sync::atomic::Ordering::Relaxed);
    }

    /// Returns the shared pad index (for use in input callbacks).
    pub fn pad_index_shared(&self) -> Arc<std::sync::atomic::AtomicUsize> {
        Arc::clone(&self.pad_index)
    }

    pub fn set_connection(&mut self, conn: CommandHandle) {
        self.connection = Some(conn);
    }

    pub fn connection(&self) -> Option<&CommandHandle> {
        self.connection.as_ref()
    }

    pub fn connection_mut(&mut self) -> Option<&mut CommandHandle> {
        self.connection.as_mut()
    }

    /// Returns true if fully connected (device info received + config available).
    pub fn is_connected(&self) -> bool {
        self.connection
            .as_ref()
            .is_some_and(|c| c.is_connected_with_info() && self.have_config)
    }

    pub fn get_info(&self) -> SmxInfo {
        let Some(conn) = &self.connection else {
            return SmxInfo::default();
        };
        if !conn.is_connected_with_info() || !self.have_config {
            return SmxInfo::default();
        }
        let di = conn.device_info();
        let has_serial = di.serial.chars().any(|c| c != '0' && c != 'f');
        SmxInfo {
            connected: true,
            is_player2: di.is_player2,
            has_serial_number: has_serial,
            serial: di.serial.clone(),
            firmware_version: di.firmware_version,
        }
    }

    pub fn input_state(&self) -> u16 {
        self.connection.as_ref().map_or(0, |c| c.input_state())
    }

    pub fn get_config(&self) -> Option<SmxConfig> {
        if !self.is_connected() {
            return None;
        }
        Some(if self.send_config {
            self.wanted_config
        } else {
            self.config
        })
    }

    /// The master version of `get_config`, without copying the configuration.
    pub fn master_version(&self) -> Option<u8> {
        self.is_connected().then_some(if self.send_config {
            self.wanted_config.master_version
        } else {
            self.config.master_version
        })
    }

    pub fn set_config(&mut self, config: SmxConfig) {
        if !self.is_connected() {
            return;
        }
        self.wanted_config = config;
        self.send_config = true;
    }

    pub fn set_sensor_test_mode(&mut self, mode: SensorTestMode) {
        self.sensor_test_mode = mode;
    }

    /// Seconds until the next sensor-test request is due, for the main loop to
    /// time its wake precisely (so polling holds its target rate instead of being
    /// rounded up to a coarse poll interval). `None` when test mode is off.
    ///
    /// While a request is outstanding we return the time until its timeout (the
    /// response itself wakes the loop sooner); once answered we return the time
    /// left in the pacing interval.
    pub fn next_sensor_request_in_secs(&self) -> Option<f64> {
        if self.sensor_test_mode == SensorTestMode::Off {
            return None;
        }
        let elapsed = self
            .sensor_request_sent_at
            .map_or(f64::INFINITY, |s| s.elapsed().as_secs_f64());
        let target = if self.waiting_for_sensor_response != SensorTestMode::Off {
            SENSOR_TEST_TIMEOUT_SECONDS
        } else {
            SENSOR_TEST_REQUEST_INTERVAL_SECONDS
        };
        Some((target - elapsed).max(0.0))
    }

    pub fn get_test_data(&self) -> Option<&SensorTestData> {
        if self.have_sensor_test_data {
            Some(&self.sensor_test_data)
        } else {
            None
        }
    }

    pub fn factory_reset(&mut self) {
        let Some(conn) = &mut self.connection else {
            return;
        };
        if !conn.is_connected_with_info() {
            return;
        }
        let fw = conn.device_info().firmware_version;
        conn.send_command(b"f\n", None);
        conn.send_command(if fw >= 5 { b"G" } else { b"g\n" }, None);
    }

    pub fn force_recalibration(&mut self) {
        let Some(conn) = &mut self.connection else {
            return;
        };
        conn.send_command(b"C\n", None);
    }

    pub fn close(&mut self) {
        if let Some(conn) = &mut self.connection {
            conn.close();
        }
        self.connection = None;
        self.have_config = false;
        self.call_update(UpdateReason::Disconnected);
    }

    /// Main update loop, called from the I/O thread.
    pub fn update(&mut self) -> Result<(), crate::controller::error::SmxError> {
        let Some(conn) = &self.connection else {
            return Ok(());
        };
        if !conn.is_connected_with_info() {
            // Still need to process I/O for the handshake to complete.
            let conn = self.connection.as_mut().unwrap();
            conn.update()?;
            return Ok(());
        }

        self.check_active();
        self.send_config_if_needed();
        self.update_sensor_test_mode();

        let conn = self.connection.as_mut().unwrap();
        conn.update()?;
        self.handle_packets();
        Ok(())
    }

    // ─── Private ─────────────────────────────────────────────────────────────

    fn call_update(&self, reason: UpdateReason) {
        if let Some(cb) = &self.update_callback {
            let event = match reason {
                UpdateReason::Connected => SmxEvent::Connected {
                    pad: self.pad_index.load(std::sync::atomic::Ordering::Relaxed),
                    info: self.get_info(),
                },
                UpdateReason::Disconnected => SmxEvent::Disconnected {
                    pad: self.pad_index.load(std::sync::atomic::Ordering::Relaxed),
                },
                UpdateReason::ConfigUpdated => SmxEvent::ConfigUpdated {
                    pad: self.pad_index.load(std::sync::atomic::Ordering::Relaxed),
                },
                UpdateReason::SensorTestData => SmxEvent::SensorTestData {
                    pad: self.pad_index.load(std::sync::atomic::Ordering::Relaxed),
                    data: self.sensor_test_data.clone(),
                },
                UpdateReason::InputState => SmxEvent::InputState {
                    pad: self.pad_index.load(std::sync::atomic::Ordering::Relaxed),
                    state: self.input_state(),
                },
                UpdateReason::Updated => return,
            };
            cb(event);
        }
    }

    fn check_active(&mut self) {
        let conn = self.connection.as_mut().unwrap();
        if !conn.is_connected_with_info() || conn.is_active() {
            return;
        }
        conn.set_active(true);
        let fw = conn.device_info().firmware_version;
        conn.send_command(if fw >= 5 { b"G" } else { b"g\n" }, None);
    }

    fn handle_packets(&mut self) {
        while let Some(buf) = self.connection.as_mut().unwrap().read_packet() {
            match buf.first() {
                Some(b'y') => self.handle_sensor_test_response(&buf),
                Some(b'g' | b'G') => self.handle_config_packet(&buf),
                _ => {}
            }
            self.connection.as_mut().unwrap().recycle_packet(buf);
        }
    }

    #[inline(never)]
    fn load_legacy_config(&mut self, payload: &[u8]) {
        self.raw_old_config.clear();
        self.raw_old_config.extend_from_slice(payload);
        if payload.len() >= size_of::<OldSmxConfig>() {
            convert_to_new_config(payload, &mut self.config);
        } else {
            let mut padded = [0; size_of::<OldSmxConfig>()];
            padded[..payload.len()].copy_from_slice(payload);
            convert_to_new_config(&padded, &mut self.config);
        }
    }

    fn handle_config_packet(&mut self, buf: &[u8]) {
        if buf.len() < 2 {
            return;
        }
        let size = buf[1] as usize;
        if buf.len() < size + 2 {
            return;
        }
        let payload = &buf[2..2 + size];

        if buf[0] == b'g' {
            // Legacy config — convert to new format.
            self.load_legacy_config(payload);
        } else {
            self.config.update_from_wire(payload);
        }

        self.have_config = true;
        if self.update_callback.is_some() {
            self.call_update(UpdateReason::ConfigUpdated);
        }
    }

    fn send_config_if_needed(&mut self) {
        if !self.is_connected() || !self.send_config || self.sending_config {
            return;
        }

        // Rate limit.
        let now = Instant::now();
        if let Some(delay_until) = self.delay_config_until
            && now < delay_until
        {
            return;
        }
        self.delay_config_until =
            Some(now + std::time::Duration::from_secs_f64(CONFIG_WRITE_RATE_LIMIT_SECONDS));

        let conn = self.connection.as_mut().unwrap();
        let fw = conn.device_info().firmware_version;

        let cmd_data = if fw >= 5 {
            let config_bytes = self.wanted_config.as_bytes();
            let mut data = Vec::with_capacity(2 + config_bytes.len());
            data.push(b'W');
            data.push(config_bytes.len() as u8);
            data.extend_from_slice(config_bytes);
            data
        } else {
            let mut old_data = self.raw_old_config.clone();
            convert_to_old_config(&self.wanted_config, &mut old_data);
            let mut data = Vec::with_capacity(2 + old_data.len());
            data.push(b'w');
            data.push(old_data.len() as u8);
            data.extend_from_slice(&old_data);
            data
        };

        self.sending_config = true;
        // The C++ version uses a callback to clear `sending_config` asynchronously,
        // but since we send synchronously here, we just clear it immediately.
        conn.send_command(&cmd_data, None);
        self.send_config = false;
        self.sending_config = false;

        // Update cached config optimistically.
        self.config = self.wanted_config;

        // Read back to verify.
        conn.send_command(if fw >= 5 { b"G" } else { b"g\n" }, None);
    }

    fn update_sensor_test_mode(&mut self) {
        if self.sensor_test_mode == SensorTestMode::Off {
            return;
        }

        if let Some(sent_at) = self.sensor_request_sent_at {
            let elapsed = sent_at.elapsed().as_secs_f64();
            if self.waiting_for_sensor_response != SensorTestMode::Off {
                // A request is still outstanding; only re-send if it timed out.
                if elapsed < SENSOR_TEST_TIMEOUT_SECONDS {
                    return;
                }
            } else if elapsed < SENSOR_TEST_REQUEST_INTERVAL_SECONDS {
                // Got the response; pace the next request so light frames get
                // pipeline time in between rather than being starved.
                return;
            }
        }

        self.waiting_for_sensor_response = self.sensor_test_mode;
        self.sensor_request_sent_at = Some(Instant::now());

        let cmd = [b'y', self.sensor_test_mode as u8, b'\n'];
        let conn = self.connection.as_mut().unwrap();
        // Jump ahead of any queued light frame so the response stays prompt; the
        // pacing above keeps this from monopolizing the pipeline.
        conn.send_command_priority(&cmd, None);
    }

    fn handle_sensor_test_response(&mut self, buf: &[u8]) {
        if buf.len() < 3 {
            return;
        }

        let mode_byte = buf[1];
        let size = buf[2] as usize;
        if buf.len() < size * 2 + 3 {
            return;
        }

        let mode = match mode_byte {
            b'0' => SensorTestMode::UncalibratedValues,
            b'1' => SensorTestMode::CalibratedValues,
            b'2' => SensorTestMode::Noise,
            b'3' => SensorTestMode::Tare,
            _ => return,
        };

        if self.waiting_for_sensor_response == SensorTestMode::Off {
            return;
        }
        if mode != self.waiting_for_sensor_response {
            return;
        }
        self.waiting_for_sensor_response = SensorTestMode::Off;

        if mode != self.sensor_test_mode {
            return;
        }

        // Little-endian u16 words, each holding one bit per panel.
        let (data, _) = buf[3..size * 2 + 3].as_chunks::<2>();

        let fw = self
            .connection
            .as_ref()
            .unwrap()
            .device_info()
            .firmware_version;
        self.sensor_test_data = parse_sensor_test_data(data, fw);
        self.have_sensor_test_data = true;
        self.call_update(UpdateReason::SensorTestData);
    }
}

// ─── Sensor Test Data Parsing ────────────────────────────────────────────────

/// Wire format for per-panel sensor test data (extracted bit-by-bit).
#[repr(C, packed)]
struct DetailData {
    // Byte 0: sig1:1, sig2:1, sig3:1, bad_sensor[4]:4, dummy:1
    flags: u8,
    // Bytes 1-8: sensors[4] as i16
    sensors: [i16; 4],
    // Byte 9: dip:4, bad_sensor_dip[4]:4
    dip_flags: u8,
}

const DETAIL_DATA_SIZE: usize = size_of::<DetailData>();

/// Packs the even bytes of `x` into the low half.
#[inline(always)]
const fn even_bytes(x: u64) -> u64 {
    let x = x & 0x00FF_00FF_00FF_00FF;
    let x = (x | x >> 8) & 0x0000_FFFF_0000_FFFF;
    (x | x >> 16) & 0xFFFF_FFFF
}

/// Transposes eight little-endian words: bit `j` of output byte `panel` is bit
/// `panel` of word `j`. Bits above the ninth panel are unused.
#[inline(always)]
fn transpose_words(words: &[[u8; 2]; 8]) -> [u8; NUM_PANELS] {
    let [first, second] = std::array::from_fn(|half| {
        let bytes = words.as_flattened()[half * 8..].first_chunk();
        u64::from_le_bytes(*bytes.expect("eight words hold two halves"))
    });
    // The low bytes form an 8x8 bit matrix. Swap ever larger blocks across its
    // diagonal.
    let mut x = even_bytes(first) | even_bytes(second) << 32;
    for (shift, mask) in [
        (7, 0x00AA_00AA_00AA_00AA),
        (14, 0x0000_CCCC_0000_CCCC),
        (28, 0x0000_0000_F0F0_F0F0),
    ] {
        let swap = (x ^ (x >> shift)) & mask;
        x ^= swap ^ (swap << shift);
    }
    // The ninth panel is bit 0 of each high byte. The product moves those bits
    // into the top byte in order, and no two of its terms overlap.
    let high = even_bytes(first >> 8) | even_bytes(second >> 8) << 32;
    let ninth = (high & 0x0101_0101_0101_0101).wrapping_mul(0x0102_0408_1020_4080) >> 56;
    let mut out = [0; NUM_PANELS];
    out[..8].copy_from_slice(&x.to_le_bytes());
    out[8] = ninth as u8;
    out
}

/// The low four bits as flags, lowest first.
#[inline(always)]
fn four_flags(bits: u8) -> [bool; 4] {
    std::array::from_fn(|i| (bits >> i) & 1 != 0)
}

#[allow(clippy::needless_range_loop)]
fn parse_sensor_test_data(data: &[[u8; 2]], firmware_version: u16) -> SensorTestData {
    let mut output = SensorTestData::default();

    // A short report leaves the missing bits zero.
    let mut words = [[[0u8; 2]; 8]; DETAIL_DATA_SIZE];
    let len = data.len().min(8 * DETAIL_DATA_SIZE);
    words.as_flattened_mut()[..len].copy_from_slice(&data[..len]);
    // `raw[i][panel]` is byte `i` of that panel's `DetailData`. Read it in
    // place: gathering each panel's bytes first costs more than the parsing.
    let raw = words.each_ref().map(transpose_words);

    for panel in 0..NUM_PANELS {
        // Three signature bits: 0, 1, 0.
        let flags = raw[0][panel];
        if flags & 0b111 != 0b010 {
            continue;
        }
        output.have_data_from_panel[panel] = true;

        // Bad sensor flags stay off for FSRs (firmware v5+, activates spuriously).
        if firmware_version < 5 {
            output.bad_sensor_input[panel] = four_flags(flags >> 3);
        }

        // Sensor values (i16 little-endian, bytes 1-8).
        output.sensor_level[panel] = std::array::from_fn(|s| {
            i16::from_le_bytes([raw[1 + s * 2][panel], raw[2 + s * 2][panel]])
        });

        // DIP switch and bad jumper flags (byte 9).
        output.dip_switch_per_panel[panel] = raw[9][panel] & 0x0F;
        output.bad_jumper[panel] = four_flags(raw[9][panel] >> 4);
    }

    output
}

// ─── Legacy Config Conversion ────────────────────────────────────────────────

/// Old config format used by firmware < v5.
#[repr(C, packed)]
#[derive(Clone, Copy)]
struct OldSmxConfig {
    unused1: u8,
    unused2: u8,
    unused3: u8,
    unused4: u8,
    unused5: u8,
    unused6: u8,
    master_debounce_ms: u16,
    panel_threshold_7_low: u8,
    panel_threshold_7_high: u8,
    panel_threshold_4_low: u8,
    panel_threshold_4_high: u8,
    panel_threshold_2_low: u8,
    panel_threshold_2_high: u8,
    panel_debounce_us: u16,
    auto_calibration_period_ms: u16,
    auto_calibration_max_deviation: u8,
    bad_sensor_minimum_delay_seconds: u8,
    auto_calibration_averages_per_update: u16,
    unused7: u8,
    unused8: u8,
    panel_threshold_1_low: u8,
    panel_threshold_1_high: u8,
    enabled_sensors: [u8; 5],
    auto_lights_timeout: u8,
    step_color: [u8; 27],
    panel_rotation: u8,
    auto_calibration_samples_per_average: u16,
    master_version: u8,
    config_version: u8,
    unused9: [u8; 10],
    panel_threshold_0_low: u8,
    panel_threshold_0_high: u8,
    panel_threshold_3_low: u8,
    panel_threshold_3_high: u8,
    panel_threshold_5_low: u8,
    panel_threshold_5_high: u8,
    panel_threshold_6_low: u8,
    panel_threshold_6_high: u8,
    panel_threshold_8_low: u8,
    panel_threshold_8_high: u8,
    debounce_delay_ms: u16,
    padding: [u8; 164],
}

fn convert_to_new_config(old_bytes: &[u8], config: &mut SmxConfig) {
    assert!(old_bytes.len() >= size_of::<OldSmxConfig>());
    let old: OldSmxConfig = unsafe { std::ptr::read_unaligned(old_bytes.as_ptr().cast()) };

    config.debounce_nodelay_ms = old.master_debounce_ms;

    config.panel_settings[7].load_cell_low_threshold = old.panel_threshold_7_low;
    config.panel_settings[7].load_cell_high_threshold = old.panel_threshold_7_high;
    config.panel_settings[4].load_cell_low_threshold = old.panel_threshold_4_low;
    config.panel_settings[4].load_cell_high_threshold = old.panel_threshold_4_high;
    config.panel_settings[2].load_cell_low_threshold = old.panel_threshold_2_low;
    config.panel_settings[2].load_cell_high_threshold = old.panel_threshold_2_high;

    config.panel_debounce_us = old.panel_debounce_us;
    config.auto_calibration_max_deviation = old.auto_calibration_max_deviation;
    config.bad_sensor_minimum_delay_seconds = old.bad_sensor_minimum_delay_seconds;
    config.auto_calibration_averages_per_update = old.auto_calibration_averages_per_update;

    config.panel_settings[1].load_cell_low_threshold = old.panel_threshold_1_low;
    config.panel_settings[1].load_cell_high_threshold = old.panel_threshold_1_high;

    config.enabled_sensors = old.enabled_sensors;
    config.auto_lights_timeout = old.auto_lights_timeout;
    config.step_color = old.step_color;
    config.panel_rotation = old.panel_rotation;
    config.auto_calibration_samples_per_average = old.auto_calibration_samples_per_average;

    if old.config_version == 0xFF {
        return;
    }

    config.master_version = old.master_version;
    config.config_version = old.config_version;

    if old.config_version < 2 {
        return;
    }

    config.panel_settings[0].load_cell_low_threshold = old.panel_threshold_0_low;
    config.panel_settings[0].load_cell_high_threshold = old.panel_threshold_0_high;
    config.panel_settings[3].load_cell_low_threshold = old.panel_threshold_3_low;
    config.panel_settings[3].load_cell_high_threshold = old.panel_threshold_3_high;
    config.panel_settings[5].load_cell_low_threshold = old.panel_threshold_5_low;
    config.panel_settings[5].load_cell_high_threshold = old.panel_threshold_5_high;
    config.panel_settings[6].load_cell_low_threshold = old.panel_threshold_6_low;
    config.panel_settings[6].load_cell_high_threshold = old.panel_threshold_6_high;
    config.panel_settings[8].load_cell_low_threshold = old.panel_threshold_8_low;
    config.panel_settings[8].load_cell_high_threshold = old.panel_threshold_8_high;

    if old.config_version < 3 {
        return;
    }

    config.debounce_delay_ms = old.debounce_delay_ms;
}

fn convert_to_old_config(new_config: &SmxConfig, old_data: &mut Vec<u8>) {
    if old_data.len() < 128 {
        old_data.resize(128, 0xFF);
    }

    // Remember the intended output size before resizing for pointer safety.
    let output_len = old_data.len();

    if old_data.len() < size_of::<OldSmxConfig>() {
        old_data.resize(size_of::<OldSmxConfig>(), 0);
    }

    // Write fields using raw pointer writes to avoid UB on packed struct references.
    let ptr = old_data.as_mut_ptr().cast::<OldSmxConfig>();
    unsafe {
        macro_rules! write_field {
            ($field:ident, $val:expr) => {
                std::ptr::addr_of_mut!((*ptr).$field).write_unaligned($val)
            };
        }

        write_field!(master_debounce_ms, new_config.debounce_nodelay_ms);

        write_field!(
            panel_threshold_7_low,
            new_config.panel_settings[7].load_cell_low_threshold
        );
        write_field!(
            panel_threshold_7_high,
            new_config.panel_settings[7].load_cell_high_threshold
        );
        write_field!(
            panel_threshold_4_low,
            new_config.panel_settings[4].load_cell_low_threshold
        );
        write_field!(
            panel_threshold_4_high,
            new_config.panel_settings[4].load_cell_high_threshold
        );
        write_field!(
            panel_threshold_2_low,
            new_config.panel_settings[2].load_cell_low_threshold
        );
        write_field!(
            panel_threshold_2_high,
            new_config.panel_settings[2].load_cell_high_threshold
        );

        write_field!(panel_debounce_us, new_config.panel_debounce_us);
        write_field!(
            auto_calibration_max_deviation,
            new_config.auto_calibration_max_deviation
        );
        write_field!(
            bad_sensor_minimum_delay_seconds,
            new_config.bad_sensor_minimum_delay_seconds
        );
        write_field!(
            auto_calibration_averages_per_update,
            new_config.auto_calibration_averages_per_update
        );

        write_field!(
            panel_threshold_1_low,
            new_config.panel_settings[1].load_cell_low_threshold
        );
        write_field!(
            panel_threshold_1_high,
            new_config.panel_settings[1].load_cell_high_threshold
        );

        write_field!(enabled_sensors, new_config.enabled_sensors);
        write_field!(auto_lights_timeout, new_config.auto_lights_timeout);
        write_field!(step_color, new_config.step_color);
        write_field!(panel_rotation, new_config.panel_rotation);
        write_field!(
            auto_calibration_samples_per_average,
            new_config.auto_calibration_samples_per_average
        );

        write_field!(master_version, new_config.master_version);
        write_field!(config_version, new_config.config_version);

        write_field!(
            panel_threshold_0_low,
            new_config.panel_settings[0].load_cell_low_threshold
        );
        write_field!(
            panel_threshold_0_high,
            new_config.panel_settings[0].load_cell_high_threshold
        );
        write_field!(
            panel_threshold_3_low,
            new_config.panel_settings[3].load_cell_low_threshold
        );
        write_field!(
            panel_threshold_3_high,
            new_config.panel_settings[3].load_cell_high_threshold
        );
        write_field!(
            panel_threshold_5_low,
            new_config.panel_settings[5].load_cell_low_threshold
        );
        write_field!(
            panel_threshold_5_high,
            new_config.panel_settings[5].load_cell_high_threshold
        );
        write_field!(
            panel_threshold_6_low,
            new_config.panel_settings[6].load_cell_low_threshold
        );
        write_field!(
            panel_threshold_6_high,
            new_config.panel_settings[6].load_cell_high_threshold
        );
        write_field!(
            panel_threshold_8_low,
            new_config.panel_settings[8].load_cell_low_threshold
        );
        write_field!(
            panel_threshold_8_high,
            new_config.panel_settings[8].load_cell_high_threshold
        );

        write_field!(debounce_delay_ms, new_config.debounce_delay_ms);
    }

    // Restore to the original size — only send as many bytes as the device expects.
    old_data.truncate(output_len);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sensor_test_signature_check() {
        // All zeros → sig2 should be 1 for valid data, so all-zero means invalid.
        let data = [[0u8; 2]; 80];
        let result = parse_sensor_test_data(&data, 5);
        assert!(!result.have_data_from_panel.contains(&true));
    }

    #[test]
    fn interleaved_sensor_reports_preserve_signed_values_and_firmware_flags() {
        let mut words = [0u16; 80];
        for panel in 0..NUM_PANELS {
            let mut raw = [0u8; 10];
            raw[0] = 0b0100_1010;
            raw[9] = 0b0110_0000 | panel as u8;
            let levels = [i16::MIN, -(panel as i16), 1024, i16::MAX];
            for (dst, level) in raw[1..9].chunks_exact_mut(2).zip(levels) {
                dst.copy_from_slice(&level.to_le_bytes());
            }
            for (i, word) in words.iter_mut().enumerate() {
                *word |= u16::from((raw[i / 8] >> (i % 8)) & 1) << panel;
            }
        }
        let words = words.map(u16::to_le_bytes);
        let legacy = parse_sensor_test_data(&words, 4);
        let fsr = parse_sensor_test_data(&words, 5);
        for panel in 0..NUM_PANELS {
            for report in [&legacy, &fsr] {
                assert!(report.have_data_from_panel[panel]);
                assert_eq!(
                    report.sensor_level[panel],
                    [i16::MIN, -(panel as i16), 1024, i16::MAX]
                );
                assert_eq!(report.dip_switch_per_panel[panel], panel as u8);
                assert_eq!(report.bad_jumper[panel], [false, true, true, false]);
            }
            assert_eq!(legacy.bad_sensor_input[panel], [true, false, false, true]);
            assert_eq!(fsr.bad_sensor_input[panel], [false; 4]);
        }
    }

    #[test]
    fn transpose_matches_bit_extraction_for_every_single_bit() {
        for word in 0..8 {
            for bit in 0..16 {
                let mut words = [0u16; 8];
                words[word] = 1 << bit;
                let expected = std::array::from_fn(|panel| {
                    (0..8).fold(0, |byte, j| byte | ((words[j] >> panel & 1) as u8) << j)
                });
                assert_eq!(transpose_words(&words.map(u16::to_le_bytes)), expected);
                let inverse = words.map(|w| (!w).to_le_bytes());
                assert_eq!(transpose_words(&inverse), expected.map(|b: u8| !b));
            }
        }
    }

    #[test]
    fn short_and_long_sensor_reports_only_use_the_expected_words() {
        let words: [[u8; 2]; 96] =
            std::array::from_fn(|i| (0x155u16.rotate_left(i as u32) | 0xFE00).to_le_bytes());
        for len in 0..words.len() {
            let mut padded = [[0; 2]; 80];
            let used = len.min(80);
            padded[..used].copy_from_slice(&words[..used]);
            assert_eq!(
                format!("{:?}", parse_sensor_test_data(&words[..len], 4)),
                format!("{:?}", parse_sensor_test_data(&padded, 4)),
            );
        }
    }

    #[test]
    fn old_config_roundtrip() {
        let mut config = SmxConfig {
            config_version: 3,
            master_version: 4,
            debounce_nodelay_ms: 100,
            debounce_delay_ms: 200,
            ..SmxConfig::default()
        };
        config.panel_settings[7].load_cell_low_threshold = 42;
        config.panel_settings[0].load_cell_high_threshold = 99;

        let mut old_data = Vec::new();
        convert_to_old_config(&config, &mut old_data);

        let mut padded = old_data;
        padded.resize(size_of::<OldSmxConfig>(), 0);
        let mut result = SmxConfig::default();
        convert_to_new_config(&padded, &mut result);

        let debounce_nodelay = result.debounce_nodelay_ms;
        let threshold_7_low = result.panel_settings[7].load_cell_low_threshold;
        let threshold_0_high = result.panel_settings[0].load_cell_high_threshold;
        let debounce_delay = result.debounce_delay_ms;
        let version = result.config_version;

        assert_eq!(debounce_nodelay, 100);
        assert_eq!(threshold_7_low, 42);
        assert_eq!(threshold_0_high, 99);
        assert_eq!(debounce_delay, 200);
        assert_eq!(version, 3);
    }

    #[test]
    fn convert_version_0xff_copies_base_only() {
        let mut old = vec![0u8; size_of::<OldSmxConfig>()];
        // Set config_version to 0xFF (uninitialized).
        let old_ptr = old.as_mut_ptr().cast::<OldSmxConfig>();
        unsafe { std::ptr::addr_of_mut!((*old_ptr).config_version).write_unaligned(0xFF) };
        unsafe { std::ptr::addr_of_mut!((*old_ptr).master_debounce_ms).write_unaligned(500) };
        unsafe { std::ptr::addr_of_mut!((*old_ptr).panel_threshold_7_low).write_unaligned(77) };
        unsafe { std::ptr::addr_of_mut!((*old_ptr).panel_threshold_0_low).write_unaligned(99) }; // v2 field — should NOT be copied

        let mut config = SmxConfig::default();
        convert_to_new_config(&old, &mut config);

        let debounce = config.debounce_nodelay_ms;
        let t7 = config.panel_settings[7].load_cell_low_threshold;
        let t0 = config.panel_settings[0].load_cell_low_threshold;
        // masterVersion should remain as zeroed (not copied from 0xFF version).
        let mv = config.master_version;

        assert_eq!(debounce, 500);
        assert_eq!(t7, 77);
        assert_eq!(t0, 0); // v2 field not copied
        assert_eq!(mv, 0); // not copied for 0xFF version
    }

    #[test]
    fn convert_version_1_skips_v2_panels() {
        let mut old = vec![0u8; size_of::<OldSmxConfig>()];
        let old_ptr = old.as_mut_ptr().cast::<OldSmxConfig>();
        unsafe { std::ptr::addr_of_mut!((*old_ptr).config_version).write_unaligned(1) };
        unsafe { std::ptr::addr_of_mut!((*old_ptr).master_version).write_unaligned(2) };
        unsafe { std::ptr::addr_of_mut!((*old_ptr).panel_threshold_7_low).write_unaligned(50) };
        unsafe { std::ptr::addr_of_mut!((*old_ptr).panel_threshold_0_low).write_unaligned(88) }; // v2 field

        let mut config = SmxConfig::default();
        convert_to_new_config(&old, &mut config);

        let t7 = config.panel_settings[7].load_cell_low_threshold;
        let t0 = config.panel_settings[0].load_cell_low_threshold;
        let cv = config.config_version;
        let mv = config.master_version;

        assert_eq!(t7, 50);
        assert_eq!(t0, 0); // v2 field not copied for version 1
        assert_eq!(cv, 1);
        assert_eq!(mv, 2);
    }

    #[test]
    fn convert_version_2_copies_all_panels_but_not_debounce_delay() {
        let mut old = vec![0u8; size_of::<OldSmxConfig>()];
        let old_ptr = old.as_mut_ptr().cast::<OldSmxConfig>();
        unsafe { std::ptr::addr_of_mut!((*old_ptr).config_version).write_unaligned(2) };
        unsafe { std::ptr::addr_of_mut!((*old_ptr).master_version).write_unaligned(3) };
        unsafe { std::ptr::addr_of_mut!((*old_ptr).panel_threshold_0_low).write_unaligned(10) };
        unsafe { std::ptr::addr_of_mut!((*old_ptr).panel_threshold_3_low).write_unaligned(30) };
        unsafe { std::ptr::addr_of_mut!((*old_ptr).panel_threshold_5_low).write_unaligned(50) };
        unsafe { std::ptr::addr_of_mut!((*old_ptr).panel_threshold_6_low).write_unaligned(60) };
        unsafe { std::ptr::addr_of_mut!((*old_ptr).panel_threshold_8_low).write_unaligned(80) };
        unsafe { std::ptr::addr_of_mut!((*old_ptr).debounce_delay_ms).write_unaligned(999) }; // v3 field

        let mut config = SmxConfig::default();
        convert_to_new_config(&old, &mut config);

        assert_eq!(config.panel_settings[0].load_cell_low_threshold, 10);
        assert_eq!(config.panel_settings[3].load_cell_low_threshold, 30);
        assert_eq!(config.panel_settings[5].load_cell_low_threshold, 50);
        assert_eq!(config.panel_settings[6].load_cell_low_threshold, 60);
        assert_eq!(config.panel_settings[8].load_cell_low_threshold, 80);
        let dd = config.debounce_delay_ms;
        assert_eq!(dd, 0); // v3 field not copied for version 2
    }

    #[test]
    fn convert_version_3_copies_debounce_delay() {
        let mut old = vec![0u8; size_of::<OldSmxConfig>()];
        let old_ptr = old.as_mut_ptr().cast::<OldSmxConfig>();
        unsafe { std::ptr::addr_of_mut!((*old_ptr).config_version).write_unaligned(3) };
        unsafe { std::ptr::addr_of_mut!((*old_ptr).master_version).write_unaligned(4) };
        unsafe { std::ptr::addr_of_mut!((*old_ptr).debounce_delay_ms).write_unaligned(250) };
        unsafe { std::ptr::addr_of_mut!((*old_ptr).panel_threshold_0_low).write_unaligned(11) };

        let mut config = SmxConfig::default();
        convert_to_new_config(&old, &mut config);

        let dd = config.debounce_delay_ms;
        assert_eq!(dd, 250);
        assert_eq!(config.panel_settings[0].load_cell_low_threshold, 11);
    }

    #[test]
    fn convert_enabled_sensors_and_step_color() {
        let mut old = vec![0u8; size_of::<OldSmxConfig>()];
        let old_ptr = old.as_mut_ptr().cast::<OldSmxConfig>();
        unsafe { std::ptr::addr_of_mut!((*old_ptr).config_version).write_unaligned(1) };
        unsafe { std::ptr::addr_of_mut!((*old_ptr).master_version).write_unaligned(1) };
        unsafe {
            std::ptr::addr_of_mut!((*old_ptr).enabled_sensors)
                .write_unaligned([0x1F, 0x0A, 0x00, 0xFF, 0x55])
        };
        unsafe { std::ptr::addr_of_mut!((*old_ptr).step_color[0]).write_unaligned(100) };
        unsafe { std::ptr::addr_of_mut!((*old_ptr).step_color[26]).write_unaligned(200) };

        let mut config = SmxConfig::default();
        convert_to_new_config(&old, &mut config);

        assert_eq!(config.enabled_sensors, [0x1F, 0x0A, 0x00, 0xFF, 0x55]);
        assert_eq!(config.step_color[0], 100);
        assert_eq!(config.step_color[26], 200);
    }

    #[test]
    fn convert_to_old_extends_small_buffer() {
        let config = SmxConfig::default();
        let mut old_data = vec![0u8; 10]; // too small
        convert_to_old_config(&config, &mut old_data);
        assert!(old_data.len() >= 128);
    }

    #[test]
    fn get_config_returns_none_when_not_connected() {
        let device = SmxDevice::new(0);
        assert!(device.get_config().is_none());
    }

    #[test]
    fn set_config_does_nothing_when_not_connected() {
        let mut device = SmxDevice::new(0);
        device.set_config(SmxConfig::default()); // should not panic
        assert!(device.get_config().is_none());
    }

    #[test]
    fn get_config_returns_pending_after_set() {
        let fake = crate::controller::test_helpers::FakeDevice::new_auto(false, 5);
        let (poll, cmd) = crate::controller::connection::open_connection(
            "/dev/test".to_string(),
            Box::new(fake.clone()),
            Box::new(fake),
            None,
            None,
        )
        .unwrap();

        let mut device = SmxDevice::new(0);
        device.set_connection(cmd);

        // Connect.
        for _ in 0..20 {
            device.update().unwrap();
            // Writes are async now; give the writer thread a beat so the fake
            // device's write-triggered response is queued before the poll.
            std::thread::sleep(std::time::Duration::from_millis(1));
            poll.poll(0);
            if device.is_connected() {
                break;
            }
        }
        assert!(device.is_connected());

        // Set a modified config.
        let mut cfg = device.get_config().unwrap();
        cfg.auto_lights_timeout = 99;
        device.set_config(cfg);

        // get_config should return the pending (optimistic) value.
        let readback = device.get_config().unwrap();
        assert_eq!(readback.auto_lights_timeout, 99);
    }

    #[test]
    fn factory_reset_does_nothing_when_not_connected() {
        let mut device = SmxDevice::new(0);
        device.factory_reset(); // should not panic
    }

    #[test]
    fn force_recalibration_does_nothing_when_not_connected() {
        let mut device = SmxDevice::new(0);
        device.force_recalibration(); // should not panic
    }
}

#[cfg(test)]
mod integration_tests {
    use super::*;
    use crate::controller::connection;
    use crate::controller::test_helpers::FakeDevice;

    #[test]
    fn device_connects_with_auto_fake() {
        let fake = FakeDevice::new_auto(false, 5);
        let (poll, cmd) = connection::open_connection(
            "/dev/test".to_string(),
            Box::new(fake.clone()),
            Box::new(fake),
            None,
            None,
        )
        .unwrap();

        let mut device = SmxDevice::new(0);
        device.set_connection(cmd);

        // Simulate the manager loop: update then poll, repeat.
        for _ in 0..20 {
            device.update().unwrap();
            // Writes are async now; give the writer thread a beat so the fake
            // device's write-triggered response is queued before the poll.
            std::thread::sleep(std::time::Duration::from_millis(1));
            poll.poll(0);
            if device.is_connected() {
                break;
            }
        }
        assert!(device.is_connected(), "Device did not connect");
        let info = device.get_info();
        assert_eq!(info.firmware_version, 5);
        assert!(!info.is_player2);
    }
}
