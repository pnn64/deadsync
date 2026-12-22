use super::{ButtonLight, CabinetLight, Player, State, lamp_bytes, light_bytes};
use deadlib_hid::{HidApi, HidDevice};
use deadlib_log::{debug, warn};
use std::time::{Duration, Instant};

const VENDOR_ID: u16 = 0x2e8a;
const PRODUCT_ID: u16 = 0x10a8;
const LIGHTING_INTERFACE: i32 = 0x02;
const REOPEN_INTERVAL: Duration = Duration::from_millis(1500);

const REPORT_ID: u8 = 0x01;
const LIGHT_COUNT: usize = 32;
const REPORT_SIZE: usize = LIGHT_COUNT + 1;
const ON: u8 = 0xff;

// One past each light index because the report ID comes first.
const P1_START_BYTE: usize = 3;
const P2_START_BYTE: usize = 4;
const CABINET_BYTE: usize = 5;
const P1_PANELS_BYTE: usize = 17;
const P2_PANELS_BYTE: usize = 25;

/// Marquee lamps from lower right to upper left, then neon.
const CABINET_LAMPS: u64 = lamp_bytes(&[
    CabinetLight::MarqueeLowerRight.bit(),
    CabinetLight::MarqueeUpperRight.bit(),
    CabinetLight::MarqueeLowerLeft.bit(),
    CabinetLight::MarqueeUpperLeft.bit(),
    CabinetLight::BassLeft.bit() | CabinetLight::BassRight.bit(),
]);
const PANEL_LAMPS: u64 = lamp_bytes(&[
    ButtonLight::Up.bit(),
    ButtonLight::Down.bit(),
    ButtonLight::Left.bit(),
    ButtonLight::Right.bit(),
]);

pub struct Driver {
    api: Option<HidApi>,
    device: Option<HidDevice>,
    last_open_attempt: Option<Instant>,
    last_report: [u8; REPORT_SIZE],
    warned_missing: bool,
}

impl Driver {
    pub const fn new() -> Self {
        Self {
            api: None,
            device: None,
            last_open_attempt: None,
            last_report: [u8::MAX; REPORT_SIZE],
            warned_missing: false,
        }
    }

    pub fn set(&mut self, state: &State) {
        let report = build_report(state);
        if report == self.last_report {
            return;
        }
        self.ensure_device();
        let Some(device) = self.device.as_ref() else {
            return;
        };
        match device.write(&report) {
            Ok(_) => {
                self.last_report = report;
            }
            Err(e) => {
                warn!("Snekboard lights write failed: {e}");
                self.drop_device();
            }
        }
    }

    fn ensure_device(&mut self) {
        if self.device.is_some() {
            return;
        }
        let now = Instant::now();
        if self
            .last_open_attempt
            .is_some_and(|last| now.duration_since(last) < REOPEN_INTERVAL)
        {
            return;
        }
        self.last_open_attempt = Some(now);
        if self.api.is_none() {
            match HidApi::new() {
                Ok(api) => self.api = Some(api),
                Err(e) => {
                    warn!("Snekboard lights hidapi init failed: {e}");
                    return;
                }
            }
        }
        let Some(api) = self.api.as_mut() else {
            return;
        };
        if let Err(e) = api.refresh_devices() {
            warn!("Snekboard lights hidapi refresh failed: {e}");
            self.api = None;
            return;
        }
        let exact = api.device_list().find(|info| {
            info.vendor_id() == VENDOR_ID
                && info.product_id() == PRODUCT_ID
                && info.interface_number() == LIGHTING_INTERFACE
        });
        let fallback = || {
            api.device_list()
                .find(|info| info.vendor_id() == VENDOR_ID && info.product_id() == PRODUCT_ID)
        };
        let Some(info) = exact.or_else(fallback) else {
            if !self.warned_missing {
                debug!("No Snekboard/Litboard lights device found");
                self.warned_missing = true;
            }
            return;
        };
        match info.open_device(api) {
            Ok(device) => {
                debug!(
                    "Opened Snekboard/Litboard lights device {:04x}:{:04x} interface {}",
                    info.vendor_id(),
                    info.product_id(),
                    info.interface_number()
                );
                self.warned_missing = false;
                self.device = Some(device);
            }
            Err(e) => {
                warn!("Snekboard lights open failed: {e}");
            }
        }
    }

    fn drop_device(&mut self) {
        self.device = None;
    }
}

fn build_report(state: &State) -> [u8; REPORT_SIZE] {
    let start = |player, byte: usize| {
        u128::from(state.menu_button(player, ButtonLight::Start)) << (8 * byte)
    };
    let cabinet = light_bytes(state.cabinet_bits(), CABINET_LAMPS);
    let low = start(Player::P1, P1_START_BYTE)
        | start(Player::P2, P2_START_BYTE)
        | (u128::from(cabinet) << (8 * CABINET_BYTE));
    let p1 = light_bytes(state.button_bits(Player::P1), PANEL_LAMPS);
    let p2 = light_bytes(state.button_bits(Player::P2), PANEL_LAMPS);
    let high = (u128::from(p1) << (8 * (P1_PANELS_BYTE - 16)))
        | (u128::from(p2) << (8 * (P2_PANELS_BYTE - 16)));
    let mut report = [0u8; REPORT_SIZE];
    report[..16].copy_from_slice(&((low * u128::from(ON)) | u128::from(REPORT_ID)).to_le_bytes());
    report[16..32].copy_from_slice(&(high * u128::from(ON)).to_le_bytes());
    report
}

#[cfg(test)]
mod tests {
    use super::*;

    const P2_START: usize = 3;
    const MARQUEE_UPPER_LEFT: usize = 7;
    const NEON: usize = 8;
    const P1_LEFT: usize = 18;
    const P1_RIGHT: usize = 19;

    #[test]
    fn report_maps_dance_lights_to_snek_connectors() {
        let mut state = State::default();
        state.set_cabinet(CabinetLight::MarqueeUpperLeft, true);
        state.set_cabinet(CabinetLight::BassRight, true);
        state.set_button(Player::P1, ButtonLight::Left, true);
        state.set_menu_button(Player::P2, ButtonLight::Start, true);

        let report = build_report(&state);
        assert_eq!(report[0], REPORT_ID);
        assert_eq!(report[MARQUEE_UPPER_LEFT + 1], ON);
        assert_eq!(report[NEON + 1], ON);
        assert_eq!(report[P1_LEFT + 1], ON);
        assert_eq!(report[P2_START + 1], ON);
        assert_eq!(report[P1_RIGHT + 1], 0);
    }
}
