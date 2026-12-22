use super::State;
use deadlib_hid::{HidApi, HidDevice};
use deadlib_log::{debug, warn};
use std::time::{Duration, Instant};

const VENDOR_ID: u16 = 0x04bd;
const PRODUCT_ID: u16 = 0x00bd;
const REOPEN_INTERVAL: Duration = Duration::from_millis(1500);

const REPORT_SIZE: usize = 3;
const REPORT_ID: u8 = 0x00;
const CABINET_REPORT: u8 = 0x01;
const PAD_REPORT: u8 = 0x02;

pub struct Driver {
    api: Option<HidApi>,
    device: Option<HidDevice>,
    last_open_attempt: Option<Instant>,
    /// Light bytes of the last written cabinet and pad reports.
    last_lights: Option<[u8; 2]>,
    warned_missing: bool,
}

impl Driver {
    pub const fn new() -> Self {
        Self {
            api: None,
            device: None,
            last_open_attempt: None,
            last_lights: None,
            warned_missing: false,
        }
    }

    pub fn set(&mut self, state: &State) {
        let cabinet = build_cabinet_report(state);
        let pad = build_pad_report(state);
        // Only the last byte of each report varies.
        let lights = Some([cabinet[2], pad[2]]);
        if lights == self.last_lights {
            return;
        }
        self.ensure_device();
        let Some(device) = self.device.as_ref() else {
            return;
        };
        if let Err(e) = device.write(&cabinet) {
            warn!("HidBlueDot cabinet lights write failed: {e}");
            self.drop_device();
            return;
        }
        if let Err(e) = device.write(&pad) {
            warn!("HidBlueDot pad lights write failed: {e}");
            self.drop_device();
            return;
        }
        self.last_lights = lights;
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
                    warn!("HidBlueDot lights hidapi init failed: {e}");
                    return;
                }
            }
        }
        let Some(api) = self.api.as_mut() else {
            return;
        };
        if let Err(e) = api.refresh_devices() {
            warn!("HidBlueDot lights hidapi refresh failed: {e}");
            self.api = None;
            return;
        }
        let Some(info) = api
            .device_list()
            .find(|info| info.vendor_id() == VENDOR_ID && info.product_id() == PRODUCT_ID)
        else {
            if !self.warned_missing {
                debug!("No HidBlueDot lights device found");
                self.warned_missing = true;
            }
            return;
        };
        match info.open_device(api) {
            Ok(device) => {
                debug!(
                    "Opened HidBlueDot lights device {:04x}:{:04x} interface {}",
                    info.vendor_id(),
                    info.product_id(),
                    info.interface_number()
                );
                self.warned_missing = false;
                self.device = Some(device);
            }
            Err(e) => {
                warn!("HidBlueDot lights open failed: {e}");
            }
        }
    }

    fn drop_device(&mut self) {
        self.device = None;
    }
}

const fn build_cabinet_report(state: &State) -> [u8; REPORT_SIZE] {
    [
        REPORT_ID,
        CABINET_REPORT,
        state.marquee_and_starts() | (state.bass_bit() << 2),
    ]
}

const fn build_pad_report(state: &State) -> [u8; REPORT_SIZE] {
    [REPORT_ID, PAD_REPORT, state.pads_udlr()]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{ButtonLight, CabinetLight, Player};

    const CAB_MARQUEE_UPPER_LEFT: u8 = 0;
    const CAB_P1_START: u8 = 4;
    const CAB_BASS: u8 = 6;
    const PAD_P1_LEFT: u8 = 2;
    const PAD_P2_DOWN: u8 = 5;

    #[test]
    fn reports_use_hid_blue_dot_bit_order() {
        let mut state = State::default();
        state.set_cabinet(CabinetLight::MarqueeUpperLeft, true);
        state.set_cabinet(CabinetLight::BassRight, true);
        state.set_button(Player::P1, ButtonLight::Left, true);
        state.set_menu_button(Player::P1, ButtonLight::Start, true);
        state.set_button(Player::P2, ButtonLight::Down, true);

        assert_eq!(
            build_cabinet_report(&state),
            [
                REPORT_ID,
                CABINET_REPORT,
                (1u8 << CAB_MARQUEE_UPPER_LEFT) | (1u8 << CAB_P1_START) | (1u8 << CAB_BASS)
            ]
        );
        assert_eq!(
            build_pad_report(&state),
            [
                REPORT_ID,
                PAD_REPORT,
                (1u8 << PAD_P1_LEFT) | (1u8 << PAD_P2_DOWN)
            ]
        );
    }
}
