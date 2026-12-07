//! `StepManiaX` FSR sensor monitor using the shared `SmxManager`.

use deadsync_input::fsr::{
    BackendKind, ButtonLabel, ButtonView, ButtonViews, PadDeviceId, PadView, SensorView,
    SensorViews, ValueCurve,
};
use deadsync_smx::{self as smx, SensorTestData, SensorTestMode, SmxConfig};
use std::fmt::Write as _;
use std::sync::Arc;
use std::time::SystemTime;

pub const PANEL_SENSOR_COUNT: usize = 4;
pub const SMX_BUTTON_COUNT: usize = 4;
pub const SMX_BUTTON_LABELS: [&str; SMX_BUTTON_COUNT] = ["L", "D", "U", "R"];

pub const MIN_FSR_THRESHOLD: u16 = 5;
pub const MAX_FSR_THRESHOLD: u16 = 250;

/// Debounce edit bounds (microseconds). Firmware default is 4000us (4.0ms);
/// we never let the user drop below 0.5ms.
pub const MIN_DEBOUNCE_US: u16 = 500;
pub const MAX_DEBOUNCE_US: u16 = 25000;

// Pre-v5 load-cell pads: 8-bit thresholds (20-200) and raw live values that
// reach 500 (no >>2). The display scale is capped at 250 so the threshold band
// uses most of the bar's height (200 sits at 80%) instead of topping out
// midway; readings past 250 show a full bar but the numeric readout still
// reports the true value up to `LOADCELL_RAW_MAX`.
pub const MIN_LOADCELL_THRESHOLD: u16 = 20;
pub const MAX_LOADCELL_THRESHOLD: u16 = 200;
pub const FSR_VALUE_SCALE: u16 = 250;
pub const LOADCELL_VALUE_SCALE: u16 = 250;
pub const LOADCELL_RAW_MAX: u16 = 500;
const FSR_VALUE_CURVE: ValueCurve = ValueCurve::linear(FSR_VALUE_SCALE);
const LOADCELL_VALUE_CURVE: ValueCurve = ValueCurve::linear(LOADCELL_VALUE_SCALE);

/// Panels exposed for config: (`panel_index`, label), in L/D/U/R order.
const VIEW_PANELS: [(usize, &str); SMX_BUTTON_COUNT] = [(3, "L"), (7, "D"), (1, "U"), (5, "R")];

/// Edge label for each of a panel's four FSR sensors, by firmware index.
pub const SENSOR_EDGE_LABELS: [&str; PANEL_SENSOR_COUNT] = ["L", "R", "U", "D"];
/// Firmware-index order to display the sensors in so they read L, D, U, R.
pub const SENSOR_DISPLAY_ORDER: [usize; PANEL_SENSOR_COUNT] = [0, 3, 2, 1];

pub struct Monitor {
    /// Whether the config screen has requested live reads (sensor test mode).
    read_active: bool,
    device_names: [Option<CachedDeviceName>; 2],
}

struct CachedDeviceName {
    serial: String,
    label: Arc<str>,
}

impl Monitor {
    pub const fn new() -> Self {
        Self {
            read_active: false,
            device_names: [None, None],
        }
    }

    /// Toggle live sensor reads (test mode) on all connected pads. Called by
    /// the config screen on enter/leave.
    pub fn set_active(&mut self, active: bool) {
        if self.read_active == active {
            return;
        }
        self.read_active = active;
        let mode = if active {
            SensorTestMode::CalibratedValues
        } else {
            SensorTestMode::Off
        };
        for pad in 0..2 {
            if smx::get_info(pad).connected {
                smx::set_test_mode(pad, mode);
            }
        }
    }

    /// Enumerate every connected `StepManiaX` pad (FSR or load cell) as a `PadView`.
    pub fn poll_pads_into(&mut self, pads: &mut Vec<PadView>) {
        for pad in 0..2 {
            let info = smx::get_info(pad);
            if !info.connected {
                continue;
            }
            let Some(config) = smx::get_config(pad) else {
                continue;
            };
            let fsr = is_fsr(&config);
            // Ensure test mode is on so sensor levels are populated.
            if !self.read_active {
                smx::set_test_mode(pad, SensorTestMode::CalibratedValues);
            }
            let test_data = smx::get_test_data(pad);
            let input_state = smx::manager().map_or(0, |m| m.get_input_state(pad));
            // Player side is the slot (the SDK orders slot 0 = P1, slot 1 = P2
            // per the pad→player assignment), not the raw jumper bit.
            let device_name = self.device_name(pad, &info.serial);

            let buttons: ButtonViews = VIEW_PANELS
                .iter()
                .map(|&(panel, label)| {
                    if fsr {
                        fsr_button(&config, panel, label, test_data.as_ref(), input_state)
                    } else {
                        load_cell_button(&config, panel, label, test_data.as_ref(), input_state)
                    }
                })
                .collect();

            // Read packed u16 fields by copy (no references into a packed struct).
            let max_tare = config.auto_calibration_max_tare;
            let debounce_us = config.panel_debounce_us;
            // Load-cell pads are Simple-only (no per-sensor config); they show
            // their four corner readings as separate bars but share one threshold.
            pads.push(PadView {
                host_controls: None,
                device_id: PadDeviceId {
                    backend: BackendKind::Smx,
                    index: pad,
                },
                device_name,
                thresholds_editable: true,
                status: None,
                is_p2_side: pad == 1,
                buttons,
                supports_advanced: fsr,
                simple_per_sensor_bars: !fsr,
                supports_sensor_toggle: fsr,
                auto_recalibration: if fsr { Some(max_tare != 0) } else { None },
                debounce_micros: if fsr { Some(debounce_us) } else { None },
            });
        }
    }

    fn device_name(&mut self, pad: usize, serial: &str) -> Arc<str> {
        let cached = &mut self.device_names[pad];
        if let Some(cached) = cached.as_ref()
            && cached.serial == serial
        {
            return Arc::clone(&cached.label);
        }
        let label: Arc<str> = format!(
            "StepManiaX P{} [{}]",
            if pad == 1 { 2 } else { 1 },
            smx::serial_prefix(serial),
        )
        .into();
        *cached = Some(CachedDeviceName {
            serial: serial.to_owned(),
            label: Arc::clone(&label),
        });
        label
    }

    /// Set an FSR panel threshold: we write `high = value`, `low = value - 1`.
    /// `sensor = Some(i)` targets one sensor, `None` every sensor in the
    /// panel. Load-cell pads are rejected; their press/release pair is edited
    /// atomically through `set_threshold_pair`.
    pub fn set_threshold(
        &self,
        device: PadDeviceId,
        button: usize,
        sensor: Option<usize>,
        value: u16,
    ) -> bool {
        if device.backend != BackendKind::Smx || button >= SMX_BUTTON_COUNT {
            return false;
        }
        let pad = device.index;
        let info = smx::get_info(pad);
        if !info.connected {
            deadlib_log::trace!("SMX: set_threshold pad {pad} rejected (not connected)");
            return false;
        }
        let Some(mut config) = smx::get_config(pad) else {
            deadlib_log::trace!("SMX: set_threshold pad {pad} rejected (config unavailable)");
            return false;
        };
        let (panel, _) = VIEW_PANELS[button];
        if !is_fsr(&config) {
            deadlib_log::trace!("SMX: set_threshold pad {pad} rejected (load-cell pad uses pair edits)");
            return false;
        }
        let settings = &mut config.panel_settings[panel];

        if info.firmware_version < 5 || !(MIN_FSR_THRESHOLD..=MAX_FSR_THRESHOLD).contains(&value) {
            deadlib_log::trace!(
                "SMX: set_threshold pad {pad} panel {panel} rejected (fsr, fw {}, value {value} not in {MIN_FSR_THRESHOLD}..={MAX_FSR_THRESHOLD})",
                info.firmware_version
            );
            return false;
        }
        let high = value as u8;
        let low = high.saturating_sub(1);
        match sensor {
            Some(s) if s < PANEL_SENSOR_COUNT => {
                settings.fsr_high_threshold[s] = high;
                settings.fsr_low_threshold[s] = low;
            }
            Some(s) => {
                deadlib_log::trace!("SMX: set_threshold pad {pad} rejected (sensor {s} out of range)");
                return false;
            }
            None => {
                for s in 0..PANEL_SENSOR_COUNT {
                    settings.fsr_high_threshold[s] = high;
                    settings.fsr_low_threshold[s] = low;
                }
            }
        }
        smx::set_config(pad, config);
        deadlib_log::trace!("SMX: set_threshold pad {pad} panel {panel} sensor {sensor:?} -> {value}");
        true
    }

    /// Set a load-cell panel's press (high) and release (low) thresholds in a
    /// single config write, so the pad never observes an inverted intermediate
    /// pair. Rejects FSR pads, out-of-range values, and `release >= press`.
    pub fn set_threshold_pair(
        &self,
        device: PadDeviceId,
        button: usize,
        press: u16,
        release: u16,
    ) -> bool {
        if device.backend != BackendKind::Smx || button >= SMX_BUTTON_COUNT {
            return false;
        }
        let pad = device.index;
        if !smx::get_info(pad).connected {
            deadlib_log::trace!("SMX: set_threshold_pair pad {pad} rejected (not connected)");
            return false;
        }
        let Some(mut config) = smx::get_config(pad) else {
            deadlib_log::trace!("SMX: set_threshold_pair pad {pad} rejected (config unavailable)");
            return false;
        };
        let (panel, _) = VIEW_PANELS[button];
        if is_fsr(&config) {
            deadlib_log::trace!("SMX: set_threshold_pair pad {pad} rejected (fsr pad)");
            return false;
        }
        let range = MIN_LOADCELL_THRESHOLD..=MAX_LOADCELL_THRESHOLD;
        if !range.contains(&press) || !range.contains(&release) || release >= press {
            deadlib_log::trace!(
                "SMX: set_threshold_pair pad {pad} panel {panel} rejected (press {press} / release {release} invalid)"
            );
            return false;
        }
        let settings = &mut config.panel_settings[panel];
        settings.load_cell_high_threshold = press as u8;
        settings.load_cell_low_threshold = release as u8;
        smx::set_config(pad, config);
        deadlib_log::trace!(
            "SMX: set_threshold_pair pad {pad} panel {panel} -> press {press} release {release}"
        );
        true
    }

    /// Enable/disable one sensor of a panel via the `enabled_sensors` bitmask.
    pub fn set_sensor_enabled(
        &self,
        device: PadDeviceId,
        button: usize,
        sensor: usize,
        enabled: bool,
    ) -> bool {
        if device.backend != BackendKind::Smx
            || button >= SMX_BUTTON_COUNT
            || sensor >= PANEL_SENSOR_COUNT
        {
            return false;
        }
        let pad = device.index;
        let Some(mut config) = fsr_config_for_edit(pad, "set_sensor_enabled") else {
            return false;
        };
        let (panel, _) = VIEW_PANELS[button];
        let (byte, mask) = smx::enabled_bit(panel, sensor);
        if enabled {
            config.enabled_sensors[byte] |= mask;
        } else {
            config.enabled_sensors[byte] &= !mask;
        }
        smx::set_config(pad, config);
        deadlib_log::trace!("SMX: set_sensor_enabled pad {pad} panel {panel} sensor {sensor} -> {enabled}");
        true
    }

    /// Turn auto-recalibration on (max tare `0xFFFF`) or off (max tare `0`),
    /// matching how other `StepManiaX` SDK forks toggle it.
    pub fn set_auto_recalibration(&self, device: PadDeviceId, enabled: bool) -> bool {
        if device.backend != BackendKind::Smx {
            return false;
        }
        let pad = device.index;
        let Some(mut config) = fsr_config_for_edit(pad, "set_auto_recalibration") else {
            return false;
        };
        config.auto_calibration_max_tare = if enabled { 0xFFFF } else { 0 };
        smx::set_config(pad, config);
        deadlib_log::trace!("SMX: set_auto_recalibration pad {pad} -> {enabled}");
        true
    }

    /// Set the per-panel debounce time in microseconds.
    pub fn set_debounce_micros(&self, device: PadDeviceId, micros: u16) -> bool {
        if device.backend != BackendKind::Smx
            || !(MIN_DEBOUNCE_US..=MAX_DEBOUNCE_US).contains(&micros)
        {
            return false;
        }
        let pad = device.index;
        let Some(mut config) = fsr_config_for_edit(pad, "set_debounce_micros") else {
            return false;
        };
        config.panel_debounce_us = micros;
        smx::set_config(pad, config);
        deadlib_log::trace!("SMX: set_debounce_micros pad {pad} -> {micros}us");
        true
    }

    pub fn debug_dump(&self) -> String {
        let mut out = String::new();
        let _ = writeln!(out, "DeadSync StepManiaX FSR debug dump");
        let _ = writeln!(out, "generated: {:?}", SystemTime::now());
        let _ = writeln!(out);

        for pad in 0..2 {
            let info = smx::get_info(pad);
            if !info.connected {
                let _ = writeln!(out, "Pad {pad}: not connected");
                continue;
            }
            let _ = writeln!(
                out,
                "Pad {pad}: P{} (jumper P{}) fw={} serial={}",
                if pad == 1 { 2 } else { 1 },
                if info.is_player2 { 2 } else { 1 },
                info.firmware_version,
                info.serial
            );
            if let Some(config) = smx::get_config(pad) {
                let _ = writeln!(out, "  is_fsr: {}", is_fsr(&config));
                for panel in 0..smx::PANEL_COUNT {
                    let s = &config.panel_settings[panel];
                    let _ = writeln!(
                        out,
                        "  panel {panel} fsr_low: [{}, {}, {}, {}]",
                        s.fsr_low_threshold[0],
                        s.fsr_low_threshold[1],
                        s.fsr_low_threshold[2],
                        s.fsr_low_threshold[3]
                    );
                }
            }
            if let Some(data) = smx::get_test_data(pad) {
                for panel in 0..smx::PANEL_COUNT {
                    if !data.have_data_from_panel[panel] {
                        let _ = writeln!(out, "  panel {panel} sensors: [no data]");
                        continue;
                    }
                    let _ = writeln!(
                        out,
                        "  panel {panel} sensors: [{}, {}, {}, {}]",
                        data.sensor_level[panel][0],
                        data.sensor_level[panel][1],
                        data.sensor_level[panel][2],
                        data.sensor_level[panel][3]
                    );
                }
            }
            let _ = writeln!(out);
        }
        out
    }
}

impl Drop for Monitor {
    fn drop(&mut self) {
        if self.read_active {
            for pad in 0..2 {
                if smx::get_info(pad).connected {
                    smx::set_test_mode(pad, SensorTestMode::Off);
                }
            }
        }
    }
}

/// Build an FSR panel's button view from the live config: four edge sensors
/// (displayed L,D,U,R), each with its own threshold and enable bit. The panel
/// pressed state comes from the firmware's input bitmask.
fn fsr_button(
    config: &SmxConfig,
    panel: usize,
    label: &'static str,
    test_data: Option<&SensorTestData>,
    input_state: u16,
) -> ButtonView {
    let settings = &config.panel_settings[panel];
    let readings = SENSOR_DISPLAY_ORDER.map(|s| SensorReading {
        firmware_index: s,
        label: Some(SENSOR_EDGE_LABELS[s]),
        value: test_data
            .filter(|d| d.have_data_from_panel[panel])
            .map_or(0, |d| calibrate_fsr(d.sensor_level[panel][s])),
        threshold: u16::from(settings.fsr_high_threshold[s]),
        enabled: sensor_enabled(config, panel, s),
    });
    fsr_button_view(label, readings, input_state & (1u16 << panel) != 0)
}

/// Build a load-cell panel's button view from the live config: four corner
/// readings sharing the panel's press/release pair. The panel pressed state
/// comes from the firmware's input bitmask (its own hysteresis).
fn load_cell_button(
    config: &SmxConfig,
    panel: usize,
    label: &'static str,
    test_data: Option<&SensorTestData>,
    input_state: u16,
) -> ButtonView {
    let settings = &config.panel_settings[panel];
    let values = std::array::from_fn(|s| {
        test_data
            .filter(|d| d.have_data_from_panel[panel])
            .map_or(0, |d| calibrate_load_cell(d.sensor_level[panel][s]))
    });
    load_cell_button_view(
        label,
        values,
        u16::from(settings.load_cell_high_threshold),
        u16::from(settings.load_cell_low_threshold),
        input_state & (1u16 << panel) != 0,
    )
}

/// One sensor's inputs for the shared button-view builders below, which both
/// the live backend and the mock use so their presentation can't diverge.
pub struct SensorReading {
    pub firmware_index: usize,
    pub label: Option<&'static str>,
    pub value: u16,
    pub threshold: u16,
    pub enabled: bool,
}

/// Assemble an FSR-style button view (per-sensor thresholds and enable bits).
/// `panel_active` is the panel's pressed state; per-sensor `active` stays the
/// instantaneous comparison the Advanced view tunes against.
pub fn fsr_button_view(
    label: &'static str,
    readings: [SensorReading; PANEL_SENSOR_COUNT],
    panel_active: bool,
) -> ButtonView {
    let mut aggregate_value = 0;
    let mut aggregate_threshold = 0;
    let sensors: SensorViews = readings
        .iter()
        .map(|r| {
            aggregate_value = aggregate_value.max(r.value);
            aggregate_threshold = aggregate_threshold.max(r.threshold);
            SensorView {
                release_threshold: None,
                baseline: None,
                firmware_index: r.firmware_index,
                label: r.label,
                raw_value: r.value,
                value_norm: FSR_VALUE_CURVE.normalize(r.value),
                raw_threshold: r.threshold,
                threshold_norm: FSR_VALUE_CURVE.normalize(r.threshold),
                active: r.value >= r.threshold && r.threshold > 0,
                enabled: r.enabled,
            }
        })
        .collect();
    ButtonView {
        label: ButtonLabel::Named(label),
        sensors,
        min_raw_threshold: MIN_FSR_THRESHOLD,
        max_raw_threshold: MAX_FSR_THRESHOLD,
        aggregate_value,
        aggregate_threshold,
        active: panel_active,
        value_curve: FSR_VALUE_CURVE,
        release_threshold: None,
    }
}

/// Assemble a load-cell button view: four corner readings (numbered 1-4 in
/// the UI) sharing one press/release pair. Per-sensor `active` mirrors the
/// panel state so the view can never disagree with what the bars show.
pub fn load_cell_button_view(
    label: &'static str,
    values: [u16; PANEL_SENSOR_COUNT],
    press: u16,
    release: u16,
    panel_active: bool,
) -> ButtonView {
    let mut aggregate_value = 0;
    let sensors: SensorViews = values
        .iter()
        .enumerate()
        .map(|(s, &raw_value)| {
            aggregate_value = aggregate_value.max(raw_value);
            SensorView {
                release_threshold: None,
                baseline: None,
                firmware_index: s,
                label: None, // corners, not edges -> numbered 1-4 in the UI
                raw_value,
                value_norm: LOADCELL_VALUE_CURVE.normalize(raw_value),
                raw_threshold: press,
                threshold_norm: LOADCELL_VALUE_CURVE.normalize(press),
                active: panel_active,
                enabled: true,
            }
        })
        .collect();
    ButtonView {
        label: ButtonLabel::Named(label),
        sensors,
        min_raw_threshold: MIN_LOADCELL_THRESHOLD,
        max_raw_threshold: MAX_LOADCELL_THRESHOLD,
        aggregate_value,
        aggregate_threshold: press,
        active: panel_active,
        value_curve: LOADCELL_VALUE_CURVE,
        release_threshold: Some(release),
    }
}

const fn sensor_enabled(config: &SmxConfig, panel: usize, sensor: usize) -> bool {
    let (byte, mask) = smx::enabled_bit(panel, sensor);
    config.enabled_sensors[byte] & mask != 0
}

/// Fetch a firmware-5+ FSR pad's config for an FSR-only edit (per-sensor toggle,
/// auto-recalibration, debounce). Returns `None` — logging why — for a
/// disconnected pad, pre-v5 firmware, an unavailable config, or a load-cell pad.
/// `op` names the calling edit for the log line.
fn fsr_config_for_edit(pad: usize, op: &str) -> Option<SmxConfig> {
    let info = smx::get_info(pad);
    if !info.connected || info.firmware_version < 5 {
        deadlib_log::trace!(
            "SMX: {op} pad {pad} rejected (connected={}, fw {})",
            info.connected,
            info.firmware_version
        );
        return None;
    }
    let Some(config) = smx::get_config(pad) else {
        deadlib_log::trace!("SMX: {op} pad {pad} rejected (config unavailable)");
        return None;
    };
    if !is_fsr(&config) {
        deadlib_log::trace!("SMX: {op} pad {pad} rejected (load-cell pad)");
        return None;
    }
    Some(config)
}

const fn is_fsr(config: &SmxConfig) -> bool {
    deadsync_smx::is_fsr(config)
}

/// Scale a raw calibrated FSR sensor reading to the 0-250 range used by the
/// FSR thresholds, matching the official SMX config tool: clamp noise to zero,
/// then `value >> 2` (divide by 4).
const fn calibrate_fsr(value: i16) -> u16 {
    if value <= 0 {
        return 0;
    }
    (value >> 2) as u16
}

/// Load-cell readings are used unscaled (no `>>2`), clamping noise at/below
/// zero to zero and capping at the hardware's 500 ceiling. The display scale
/// (250) only affects the bars; the numeric readout shows this raw value.
fn calibrate_load_cell(value: i16) -> u16 {
    if value <= 0 {
        return 0;
    }
    (value as u16).min(LOADCELL_RAW_MAX)
}

/// Sticky pressed state with the firmware's hysteresis: turns on at/above the
/// press (`high`) threshold and off only below the release (`low`) threshold;
/// in between it keeps its previous state.
pub const fn hysteresis_active(was: bool, value: u16, low: u16, high: u16) -> bool {
    if high == 0 {
        false
    } else if value >= high {
        true
    } else if value < low {
        false
    } else {
        was
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hysteresis_holds_between_release_and_press() {
        // Rising: stays off through the band, on at/above press.
        assert!(!hysteresis_active(false, 69, 70, 80));
        assert!(!hysteresis_active(false, 75, 70, 80));
        assert!(hysteresis_active(false, 80, 70, 80));
        // Falling: stays on through the band, off only below release.
        assert!(hysteresis_active(true, 79, 70, 80));
        assert!(hysteresis_active(true, 70, 70, 80));
        assert!(!hysteresis_active(true, 69, 70, 80));
        // An unset press threshold never reads as pressed.
        assert!(!hysteresis_active(true, 100, 0, 0));
    }

    #[test]
    fn inline_sensor_views_preserve_order_state_and_aggregates() {
        let readings = [
            SensorReading {
                firmware_index: 0,
                label: Some("L"),
                value: 40,
                threshold: 50,
                enabled: true,
            },
            SensorReading {
                firmware_index: 3,
                label: Some("D"),
                value: 90,
                threshold: 80,
                enabled: false,
            },
            SensorReading {
                firmware_index: 2,
                label: Some("U"),
                value: 70,
                threshold: 100,
                enabled: true,
            },
            SensorReading {
                firmware_index: 1,
                label: Some("R"),
                value: 20,
                threshold: 30,
                enabled: true,
            },
        ];
        let view = fsr_button_view("L", readings, true);

        assert_eq!(view.sensors.len(), PANEL_SENSOR_COUNT);
        assert_eq!(
            view.sensors
                .iter()
                .map(|sensor| sensor.firmware_index)
                .collect::<Vec<_>>(),
            [0, 3, 2, 1]
        );
        assert_eq!(view.aggregate_value, 90);
        assert_eq!(view.aggregate_threshold, 100);
        assert!(view.active);
        assert!(!view.sensors[0].active);
        assert!(view.sensors[1].active);
        assert!(!view.sensors[1].enabled);

        let load_cell = load_cell_button_view("D", [10, 120, 80, 30], 90, 70, false);
        assert_eq!(load_cell.sensors.len(), PANEL_SENSOR_COUNT);
        assert_eq!(load_cell.aggregate_value, 120);
        assert_eq!(load_cell.aggregate_threshold, 90);
        assert_eq!(load_cell.release_threshold, Some(70));
        assert!(load_cell.sensors.iter().all(|sensor| !sensor.active));
    }

    #[test]
    fn device_name_cache_reuses_identity_and_refreshes_on_serial_change() {
        let mut monitor = Monitor::new();
        let first = monitor.device_name(0, "40eabc");
        let same = monitor.device_name(0, "40eabc");
        let changed = monitor.device_name(0, "91ff00");

        assert!(Arc::ptr_eq(&first, &same));
        assert!(!Arc::ptr_eq(&first, &changed));
        assert_eq!(first.as_ref(), "StepManiaX P1 [40ea]");
        assert_eq!(changed.as_ref(), "StepManiaX P1 [91ff]");
    }
}
