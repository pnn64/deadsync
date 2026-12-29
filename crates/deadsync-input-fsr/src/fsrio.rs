mod protocol;

#[cfg(any(
    windows,
    target_os = "linux",
    target_os = "freebsd",
    target_os = "macos"
))]
mod imp {
    use super::protocol::{
        ConfigReport, Configuration, SENSOR_COUNT, Transport, parse_config_report,
    };
    use deadlib_collection::ArrayVec;
    use deadlib_hid::{DeviceInfo, HidApi, HidDevice};
    use deadsync_input::fsr::{
        BackendKind, ButtonLabel, ButtonView, ButtonViews, PadDeviceId, PadView, SensorView,
        SensorViews, ValueCurve,
    };
    use std::cmp::min;
    use std::ffi::CString;
    use std::fmt::Write as _;
    use std::sync::Arc;
    use std::time::{Duration, Instant, SystemTime};

    const ADP_VENDOR_ID: u16 = 0x1209;
    const ADP_PRODUCT_ID: u16 = 0xB196;

    const REPORT_ID_SENSOR_VALUES: u8 = 0x01;
    const REPORT_ID_PAD_CONFIGURATION: u8 = 0x02;
    const REPORT_ID_NAME: u8 = 0x05;

    const BUTTON_COUNT: usize = 16;
    const MAX_NAME_SIZE: usize = 50;
    const MAX_SENSOR_VALUE: u16 = 850;
    const NTH_DEGREE_COEFFICIENT: f32 = 0.9;
    const FIRST_DEGREE_COEFFICIENT: f32 = 0.1;
    const VALUE_CURVE: ValueCurve = ValueCurve::quartic_blend(
        MAX_SENSOR_VALUE,
        NTH_DEGREE_COEFFICIENT,
        FIRST_DEGREE_COEFFICIENT,
    );
    const SENSOR_NORMALIZED: [f32; MAX_SENSOR_VALUE as usize + 1] = {
        let mut values = [0.0; MAX_SENSOR_VALUE as usize + 1];
        let mut raw = 0usize;
        while raw <= MAX_SENSOR_VALUE as usize {
            values[raw] = VALUE_CURVE.normalize(raw as u16);
            raw += 1;
        }
        values
    };
    const REOPEN_INTERVAL: Duration = Duration::from_millis(1500);
    const FEATURE_PROBE_IDS: [u8; 16] = [
        0x00, 0x01, 0x02, 0x03, 0x04, 0x05, 0x06, 0x07, 0x08, 0x09, 0x0A, 0x0B, 0x0C, 0x0D, 0x0E,
        0x0F,
    ];
    const FEATURE_REPORT_BUF_SIZE: usize = 256;
    const INPUT_REPORT_BUF_SIZE: usize = 256;
    const INPUT_REPORT_LIMIT: usize = 8;

    #[derive(Clone, Copy, Debug, Default)]
    struct InputReport {
        sensor_values: [u16; SENSOR_COUNT],
    }

    struct Device {
        id: usize,
        path: CString,
        handle: HidDevice,
        name: Arc<str>,
        config: Configuration,
        input: InputReport,
    }

    impl Transport for HidDevice {
        fn get_feature(&self, bytes: &mut [u8]) -> Result<usize, ()> {
            self.get_feature_report(bytes).map_err(|error| {
                deadlib_log::debug!("FSRio: get feature 0x{:02X}: {error}", bytes[0]);
            })
        }

        fn send_feature(&self, bytes: &[u8]) -> Result<(), ()> {
            // Match ADP Tool's delay before configuration/property writes.
            std::thread::sleep(Duration::from_millis(2));
            self.send_feature_report(bytes).map_err(|error| {
                deadlib_log::warn!("FSRio: send feature 0x{:02X}: {error}", bytes[0]);
            })
        }

        fn write_output(&self, bytes: &[u8]) -> Result<usize, ()> {
            self.write(bytes).map_err(|error| {
                deadlib_log::warn!("FSRio: save configuration: {error}");
            })
        }
    }

    impl Drop for Device {
        fn drop(&mut self) {
            if self.config.flush(&self.handle, Instant::now()).is_err() {
                deadlib_log::warn!(
                    "FSRio: could not save pending configuration for {} before closing",
                    self.name
                );
            }
        }
    }

    #[derive(Default)]
    pub struct Monitor {
        api: Option<HidApi>,
        devices: Vec<Device>,
        next_device_id: usize,
        last_scan_attempt: Option<Instant>,
    }

    impl Drop for Monitor {
        fn drop(&mut self) {
            // Flush while the HID API and all device handles are still alive.
            self.flush_pending_saves();
        }
    }

    impl Monitor {
        pub fn new() -> Self {
            Self::default()
        }

        /// FSRIO has no test mode. Flush pending edits when leaving the editor
        /// so an immediate unplug does not discard them.
        pub fn set_active(&mut self, active: bool) {
            if !active {
                self.flush_pending_saves();
            }
        }

        /// Service saves without scanning devices or reading sensor streams.
        pub fn poll_pending_saves(&mut self) {
            if self.devices.is_empty() {
                return;
            }
            let now = Instant::now();
            for device in &mut self.devices {
                if device.config.save_if_due(&device.handle, now).is_err() {
                    deadlib_log::warn!(
                        "FSRio: configuration save failed for {}; changes remain pending",
                        device.name
                    );
                }
            }
        }

        pub fn flush_pending_saves(&mut self) {
            if self.devices.is_empty() {
                return;
            }
            let now = Instant::now();
            for device in &mut self.devices {
                if device.config.flush(&device.handle, now).is_err() {
                    deadlib_log::warn!(
                        "FSRio: configuration save failed for {}; changes remain pending",
                        device.name
                    );
                }
            }
        }

        /// Expose every connected FSRIO board, grouping sensors by the board's
        /// sensor-to-button mapping.
        pub fn poll_pads_into(&mut self, pads: &mut Vec<PadView>) {
            self.ensure_devices();
            self.poll_pending_saves();
            self.read_pending_reports();
            pads.extend(self.devices.iter().map(pad_view));
        }

        /// Set the threshold for one or all hardware sensors mapped to a button.
        pub fn set_threshold(
            &mut self,
            device: PadDeviceId,
            button: usize,
            sensor: Option<usize>,
            value: u16,
        ) -> bool {
            if device.backend != BackendKind::Fsrio || value > MAX_SENSOR_VALUE {
                return false;
            }
            self.ensure_devices();
            let Some(device_index) = self.devices.iter().position(|d| d.id == device.index) else {
                return false;
            };
            let device = &mut self.devices[device_index];
            let mut indices =
                group_sensor_indices(&device.config.report.sensor_to_button_mapping, button);
            if indices.is_empty() {
                return false;
            }
            if let Some(index) = sensor {
                if !indices.contains(&index) {
                    return false;
                }
                indices.clear();
                indices.push(index);
            }
            // Retain the device on failure: an earlier sensor in a group may
            // already have changed and still needs its pending save.
            device
                .config
                .set_threshold(&device.handle, &indices, value, Instant::now())
                .is_ok()
        }

        /// FSRIO has no per-sensor enable bit; Advanced exposes thresholds only.
        pub const fn set_sensor_enabled(
            &self,
            _device: PadDeviceId,
            _button: usize,
            _sensor: usize,
            _enabled: bool,
        ) -> bool {
            false
        }

        /// FSRIO does not expose auto-recalibration.
        pub const fn set_auto_recalibration(&self, _device: PadDeviceId, _enabled: bool) -> bool {
            false
        }

        /// FSRIO does not expose a panel debounce setting.
        pub const fn set_debounce_micros(&self, _device: PadDeviceId, _micros: u16) -> bool {
            false
        }

        pub fn debug_dump(&mut self) -> String {
            self.ensure_devices();
            self.read_pending_reports();
            build_debug_dump(self)
        }

        fn ensure_devices(&mut self) {
            let now = Instant::now();
            if self
                .last_scan_attempt
                .is_some_and(|last| now.duration_since(last) < REOPEN_INTERVAL)
            {
                return;
            }
            self.last_scan_attempt = Some(now);
            if self.api.is_none() {
                self.api = HidApi::new().ok();
            }
            let Some(api) = self.api.as_mut() else {
                return;
            };
            if api.refresh_devices().is_err() {
                return;
            }
            let mut infos: Vec<_> = api
                .device_list()
                .filter(|info| is_known_adp(info))
                .cloned()
                .collect();
            infos.sort_unstable_by(|a, b| a.path().to_bytes().cmp(b.path().to_bytes()));
            self.devices.retain(|device| {
                infos
                    .iter()
                    .any(|info| info.path() == device.path.as_c_str())
            });

            for info in infos {
                if self
                    .devices
                    .iter()
                    .any(|device| device.path.as_c_str() == info.path())
                {
                    continue;
                }
                let Ok(handle) = info.open_device(api) else {
                    continue;
                };
                let name = read_name_from_device(&handle).unwrap_or_else(|()| "FSR Pad".to_owned());
                let Ok(config) = Configuration::read(&handle) else {
                    deadlib_log::warn!("FSRio: could not read configuration for {name}");
                    continue;
                };
                let id = self.next_device_id;
                self.next_device_id = self.next_device_id.wrapping_add(1);
                self.devices.push(Device {
                    id,
                    path: info.path().to_owned(),
                    handle,
                    name: name.into(),
                    config,
                    input: InputReport::default(),
                });
            }
        }

        fn read_pending_reports(&mut self) {
            let mut index = 0;
            while index < self.devices.len() {
                if read_pending(&mut self.devices[index]) {
                    index += 1;
                } else {
                    self.devices.remove(index);
                }
            }
        }
    }

    fn pad_view(device: &Device) -> PadView {
        PadView {
            host_controls: None,
            device_id: PadDeviceId {
                backend: BackendKind::Fsrio,
                index: device.id,
            },
            device_name: Arc::clone(&device.name),
            thresholds_editable: true,
            status: None,
            is_p2_side: false,
            buttons: button_views(&device.config.report, &device.input),
            supports_advanced: true,
            simple_per_sensor_bars: false,
            supports_sensor_toggle: false,
            auto_recalibration: None,
            debounce_micros: None,
        }
    }

    fn button_views(config: &ConfigReport, input: &InputReport) -> ButtonViews {
        let mut buttons = ButtonViews::new();
        let mut slots = [0usize; BUTTON_COUNT];
        let mut mask = mapped_button_mask(&config.sensor_to_button_mapping);
        while mask != 0 {
            let button = mask.trailing_zeros() as usize;
            slots[button] = buttons.len();
            buttons.push(ButtonView {
                label: ButtonLabel::Hid((button + 1) as u8),
                sensors: SensorViews::new(),
                min_raw_threshold: 0,
                max_raw_threshold: MAX_SENSOR_VALUE,
                aggregate_value: 0,
                aggregate_threshold: 0,
                active: false,
                value_curve: VALUE_CURVE,
                release_threshold: None,
            });
            mask &= mask - 1;
        }
        for (index, &mapped) in config.sensor_to_button_mapping.iter().enumerate() {
            if mapped < 0 || mapped as usize >= BUTTON_COUNT {
                continue;
            }
            let button = &mut buttons[slots[mapped as usize]];
            let raw_value = input.sensor_values[index];
            let raw_threshold = config.sensor_thresholds[index];
            button.aggregate_value = button.aggregate_value.max(raw_value);
            button.aggregate_threshold = button.aggregate_threshold.max(raw_threshold);
            button.sensors.push(SensorView {
                release_threshold: None,
                baseline: None,
                firmware_index: index,
                label: None,
                raw_value,
                value_norm: normalize_sensor_value(raw_value),
                raw_threshold,
                threshold_norm: normalize_sensor_value(raw_threshold),
                active: raw_value >= raw_threshold && raw_threshold > 0,
                enabled: true,
            });
        }
        for button in &mut buttons {
            button.active =
                button.aggregate_value >= button.aggregate_threshold && button.aggregate_threshold > 0;
        }
        buttons
    }

    fn read_pending(device: &mut Device) -> bool {
        let mut buf = [0u8; 64];
        loop {
            match device.handle.read_timeout(&mut buf, 0) {
                Ok(0) => return true,
                Ok(len) => {
                    if let Some(report) = parse_input_report(&buf[..len]) {
                        device.input = report;
                    }
                }
                Err(_) => return false,
            }
        }
    }

    fn build_debug_dump(monitor: &Monitor) -> String {
        let mut out = String::new();
        let _ = writeln!(out, "DeadSync FSR debug dump");
        let _ = writeln!(out, "generated: {:?}", SystemTime::now());
        let _ = writeln!(
            out,
            "supported_adp_vid_pid: {ADP_VENDOR_ID:04X}:{ADP_PRODUCT_ID:04X}"
        );
        let _ = writeln!(out);
        dump_current_monitor(&mut out, monitor);
        let _ = writeln!(out);
        dump_hid_devices(&mut out);
        out
    }

    fn dump_current_monitor(out: &mut String, monitor: &Monitor) {
        let _ = writeln!(out, "[current supported FSR monitor]");
        let _ = writeln!(out, "open_count: {}", monitor.devices.len());
        for device in &monitor.devices {
            let _ = writeln!(out, "device {}:", device.id);
            let _ = writeln!(out, "  path: {}", device.path.to_string_lossy());
            let _ = writeln!(out, "  name: {}", device.name);
            let _ = writeln!(
                out,
                "  thresholds: {:?}",
                device.config.report.sensor_thresholds
            );
            let _ = writeln!(out, "  pending_save: {}", device.config.has_pending_save());
            let _ = writeln!(
                out,
                "  release_threshold: {:.6}",
                device.config.report.release_threshold
            );
            let _ = writeln!(
                out,
                "  sensor_to_button_mapping: {:?}",
                device.config.report.sensor_to_button_mapping
            );
            let _ = writeln!(
                out,
                "  latest_sensor_values: {:?}",
                device.input.sensor_values
            );
        }
    }

    fn dump_hid_devices(out: &mut String) {
        let _ = writeln!(out, "[hidapi devices]");
        let mut api = match HidApi::new() {
            Ok(api) => api,
            Err(e) => {
                let _ = writeln!(out, "hidapi_open: error: {e}");
                return;
            }
        };
        if let Err(e) = api.refresh_devices() {
            let _ = writeln!(out, "refresh_devices: error: {e}");
            return;
        }
        let devices: Vec<DeviceInfo> = api.device_list().cloned().collect();
        let _ = writeln!(out, "count: {}", devices.len());
        for (index, info) in devices.iter().enumerate() {
            dump_device(out, &api, index, info);
        }
    }

    fn dump_device(out: &mut String, api: &HidApi, index: usize, info: &DeviceInfo) {
        let candidate = is_fsr_candidate(info);
        let _ = writeln!(out);
        let _ = writeln!(out, "[device {index}]");
        let _ = writeln!(out, "path: {}", info.path().to_string_lossy());
        let _ = writeln!(out, "vendor_id: 0x{:04X}", info.vendor_id());
        let _ = writeln!(out, "product_id: 0x{:04X}", info.product_id());
        let _ = writeln!(out, "release_number: 0x{:04X}", info.release_number());
        let _ = writeln!(out, "manufacturer: {}", opt_str(info.manufacturer_string()));
        let _ = writeln!(out, "product: {}", opt_str(info.product_string()));
        let _ = writeln!(out, "serial: {}", opt_str(info.serial_number()));
        let _ = writeln!(out, "usage_page: 0x{:04X}", info.usage_page());
        let _ = writeln!(out, "usage: 0x{:04X}", info.usage());
        let _ = writeln!(out, "interface_number: {}", info.interface_number());
        let _ = writeln!(out, "bus_type: {:?}", info.bus_type());
        let _ = writeln!(out, "fsr_candidate: {candidate}");

        match info.open_device(api) {
            Ok(device) => dump_open_device(out, info, &device, candidate),
            Err(e) => {
                let _ = writeln!(out, "open: error: {e}");
            }
        }
    }

    fn dump_open_device(out: &mut String, info: &DeviceInfo, device: &HidDevice, candidate: bool) {
        let _ = writeln!(out, "open: ok");
        dump_open_strings(out, device);
        dump_report_descriptor(out, device);
        if candidate {
            dump_feature_reports(out, device);
        } else {
            let _ = writeln!(out, "feature_reports: skipped (not FSR-like)");
        }
        dump_input_reports(out, device);
        if is_known_adp(info) {
            dump_adp_decode(out, device);
        }
    }

    fn dump_open_strings(out: &mut String, device: &HidDevice) {
        match device.get_manufacturer_string() {
            Ok(value) => {
                let _ = writeln!(out, "open_manufacturer: {}", opt_owned_str(value));
            }
            Err(e) => {
                let _ = writeln!(out, "open_manufacturer: error: {e}");
            }
        }
        match device.get_product_string() {
            Ok(value) => {
                let _ = writeln!(out, "open_product: {}", opt_owned_str(value));
            }
            Err(e) => {
                let _ = writeln!(out, "open_product: error: {e}");
            }
        }
        match device.get_serial_number_string() {
            Ok(value) => {
                let _ = writeln!(out, "open_serial: {}", opt_owned_str(value));
            }
            Err(e) => {
                let _ = writeln!(out, "open_serial: error: {e}");
            }
        }
    }

    fn dump_report_descriptor(out: &mut String, device: &HidDevice) {
        let mut buf = [0u8; deadlib_hid::MAX_REPORT_DESCRIPTOR_SIZE];
        match device.get_report_descriptor(&mut buf) {
            Ok(len) => dump_bytes(out, "report_descriptor", &buf[..len]),
            Err(e) => {
                let _ = writeln!(out, "report_descriptor: error: {e}");
            }
        }
    }

    fn dump_feature_reports(out: &mut String, device: &HidDevice) {
        let _ = writeln!(out, "feature_reports:");
        for id in FEATURE_PROBE_IDS {
            let mut buf = [0u8; FEATURE_REPORT_BUF_SIZE];
            buf[0] = id;
            match device.get_feature_report(&mut buf) {
                Ok(len) => dump_bytes(out, &format!("  id 0x{id:02X}"), &buf[..len]),
                Err(e) => {
                    let _ = writeln!(out, "  id 0x{id:02X}: error: {e}");
                }
            }
        }
    }

    fn dump_input_reports(out: &mut String, device: &HidDevice) {
        if let Err(e) = device.set_blocking_mode(false) {
            let _ = writeln!(out, "input_reports: set_nonblocking error: {e}");
            return;
        }
        let _ = writeln!(out, "input_reports:");
        let mut seen = 0usize;
        for _ in 0..INPUT_REPORT_LIMIT {
            let mut buf = [0u8; INPUT_REPORT_BUF_SIZE];
            match device.read_timeout(&mut buf, 0) {
                Ok(0) => break,
                Ok(len) => {
                    seen += 1;
                    dump_bytes(out, &format!("  sample {}", seen - 1), &buf[..len]);
                }
                Err(e) => {
                    let _ = writeln!(out, "  read_error: {e}");
                    break;
                }
            }
        }
        if seen == 0 {
            let _ = writeln!(out, "  <none queued>");
        }
    }

    fn dump_adp_decode(out: &mut String, device: &HidDevice) {
        let _ = writeln!(out, "adp_decode:");
        match read_name_from_device(device) {
            Ok(name) => {
                let _ = writeln!(out, "  name: {name}");
            }
            Err(()) => {
                let _ = writeln!(out, "  name: error");
            }
        }
        match read_config(device) {
            Ok(config) => {
                let _ = writeln!(out, "  thresholds: {:?}", config.sensor_thresholds);
                let _ = writeln!(out, "  release_threshold: {:.6}", config.release_threshold);
                let _ = writeln!(
                    out,
                    "  sensor_to_button_mapping: {:?}",
                    config.sensor_to_button_mapping
                );
            }
            Err(()) => {
                let _ = writeln!(out, "  config: error");
            }
        }
    }

    fn dump_bytes(out: &mut String, label: &str, bytes: &[u8]) {
        let _ = writeln!(out, "{label}: len={}", bytes.len());
        for (line_idx, chunk) in bytes.chunks(16).enumerate() {
            let _ = write!(out, "    {:04X}: ", line_idx * 16);
            for byte in chunk {
                let _ = write!(out, "{byte:02X} ");
            }
            for _ in chunk.len()..16 {
                let _ = write!(out, "   ");
            }
            let _ = write!(out, " ");
            for byte in chunk {
                let ch = if byte.is_ascii_graphic() || *byte == b' ' {
                    *byte as char
                } else {
                    '.'
                };
                let _ = write!(out, "{ch}");
            }
            let _ = writeln!(out);
        }
    }

    fn is_known_adp(info: &DeviceInfo) -> bool {
        info.vendor_id() == ADP_VENDOR_ID && info.product_id() == ADP_PRODUCT_ID
    }

    fn is_fsr_candidate(info: &DeviceInfo) -> bool {
        if is_known_adp(info) {
            return true;
        }
        let mut haystack = format!(
            "{} {} {}",
            info.manufacturer_string().unwrap_or(""),
            info.product_string().unwrap_or(""),
            info.path().to_string_lossy()
        );
        haystack.make_ascii_lowercase();
        [
            "fsr", "force", "dance", "step", "itg", "adp", "arrow", "sensor", "cabinet", "i/o",
            "io board", "arduino", "teensy", "pico", "rp2040", "stm32", "adafruit", "sparkfun",
            "piu", "l-tek", "ltek", "makey",
        ]
        .iter()
        .any(|needle| haystack.contains(needle))
    }

    fn opt_str(value: Option<&str>) -> &str {
        value.unwrap_or("<none>")
    }

    fn opt_owned_str(value: Option<String>) -> String {
        value.unwrap_or_else(|| "<none>".to_owned())
    }

    fn read_name_from_device(device: &HidDevice) -> Result<String, ()> {
        let mut buf = [0u8; 1 + 1 + MAX_NAME_SIZE];
        buf[0] = REPORT_ID_NAME;
        let len = device.get_feature_report(&mut buf).map_err(|_| ())?;
        parse_name_report(&buf[..len]).ok_or(())
    }

    fn read_config(device: &HidDevice) -> Result<ConfigReport, ()> {
        let mut buf = [0u8; 1 + SENSOR_COUNT * 2 + 4 + SENSOR_COUNT];
        buf[0] = REPORT_ID_PAD_CONFIGURATION;
        let len = device.get_feature_report(&mut buf).map_err(|_| ())?;
        parse_config_report(&buf[..len]).ok_or(())
    }

    fn parse_input_report(bytes: &[u8]) -> Option<InputReport> {
        let payload = match bytes {
            [REPORT_ID_SENSOR_VALUES, rest @ ..] if rest.len() >= 2 + SENSOR_COUNT * 2 => rest,
            rest if rest.len() >= 2 + SENSOR_COUNT * 2 => rest,
            _ => return None,
        };

        let sensor_values = std::array::from_fn(|index| {
            u16::from_le_bytes([payload[2 + index * 2], payload[3 + index * 2]])
        });
        Some(InputReport { sensor_values })
    }

    fn parse_name_report(bytes: &[u8]) -> Option<String> {
        if bytes.len() < 2 || bytes[0] != REPORT_ID_NAME {
            return None;
        }
        let size = min(bytes[1] as usize, bytes.len().saturating_sub(2));
        Some(String::from_utf8_lossy(&bytes[2..2 + size]).into_owned())
    }

    fn normalize_sensor_value(raw: u16) -> f32 {
        SENSOR_NORMALIZED[min(raw, MAX_SENSOR_VALUE) as usize]
    }

    const BUTTON_BITS: [u16; 256] = {
        let mut bits = [0; 256];
        let mut index = 0;
        while index < BUTTON_COUNT {
            bits[index] = 1 << index;
            index += 1;
        }
        bits
    };

    fn mapped_button_mask(mapping: &[i8; SENSOR_COUNT]) -> u16 {
        mapping
            .iter()
            .fold(0, |mask, &mapped| mask | BUTTON_BITS[mapped as u8 as usize])
    }

    fn group_sensor_indices(
        mapping: &[i8; SENSOR_COUNT],
        group: usize,
    ) -> ArrayVec<usize, SENSOR_COUNT> {
        let mut mask = mapped_button_mask(mapping);
        if group >= mask.count_ones() as usize {
            return ArrayVec::new();
        }
        for _ in 0..group {
            mask &= mask - 1;
        }
        let button = mask.trailing_zeros() as usize;
        let mut indices = ArrayVec::new();
        for (index, &mapped) in mapping.iter().enumerate() {
            if mapped as u8 as usize == button {
                indices.push(index);
            }
        }
        indices
    }

    #[cfg(test)]
    mod polling_performance {
        include!("fsrio_performance.rs");
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn mapped_button_views_follow_firmware_mapping() {
            let mut config = ConfigReport {
                sensor_to_button_mapping: [0, 2, 4, 5, -1, -1, -1, -1, -1, -1, -1, -1],
                ..ConfigReport::default()
            };
            config.sensor_thresholds[..4].copy_from_slice(&[100, 200, 300, 400]);
            let mut input = InputReport::default();
            input.sensor_values[..4].copy_from_slice(&[90, 250, 350, 390]);

            let buttons = button_views(&config, &input);
            assert_eq!(buttons.len(), 4);
            assert_eq!(
                buttons
                    .iter()
                    .map(|button| button.label)
                    .collect::<Vec<_>>(),
                [
                    ButtonLabel::Hid(1),
                    ButtonLabel::Hid(3),
                    ButtonLabel::Hid(5),
                    ButtonLabel::Hid(6),
                ]
            );
            assert_eq!(buttons[2].sensors[0].firmware_index, 2);
            assert_eq!(buttons[2].aggregate_threshold, 300);
            assert!(buttons[2].active);
            assert!(!buttons[3].active);
        }

        #[test]
        fn stock_fsrio_mapping_exposes_all_eight_buttons() {
            let mut mapping = [-1; SENSOR_COUNT];
            for (index, mapped) in mapping[..8].iter_mut().enumerate() {
                *mapped = index as i8;
            }
            let config = ConfigReport {
                sensor_to_button_mapping: mapping,
                ..ConfigReport::default()
            };
            let buttons = button_views(&config, &InputReport::default());
            assert_eq!(buttons.len(), 8);
            for (index, button) in buttons.iter().enumerate() {
                assert_eq!(button.label, ButtonLabel::Hid((index + 1) as u8));
            }
            assert_eq!(group_sensor_indices(&mapping, 7).as_slice(), [7]);
            assert!(group_sensor_indices(&mapping, 8).is_empty());
        }
    }
}

pub use imp::Monitor;
