use super::{ButtonLight, CabinetLight, Player, State, button_bit, menu_button_bit};
use deadlib_log::{debug, warn};
use std::fs::OpenOptions;
use std::io::Write;
use std::path::Path;

const ON: &[u8] = b"255";
const OFF: &[u8] = b"0";

macro_rules! led {
    ($class:literal, $output:literal, $lights:expr) => {
        MappedOutput {
            path: concat!(
                "/sys/class/leds/",
                $class,
                "::output",
                $output,
                "/brightness"
            ),
            lights: $lights,
        }
    };
}

const BASS: u32 = CabinetLight::BassLeft.bit() | CabinetLight::BassRight.bit();

/// In ascending output order, which is also the write order.
const PIUIO_OUTPUTS: [MappedOutput; 13] = [
    led!("piuio", 2, button_bit(Player::P2, ButtonLight::Up)),
    led!("piuio", 3, button_bit(Player::P2, ButtonLight::Down)),
    led!("piuio", 4, button_bit(Player::P2, ButtonLight::Left)),
    led!("piuio", 5, button_bit(Player::P2, ButtonLight::Right)),
    led!("piuio", 10, BASS),
    led!("piuio", 18, button_bit(Player::P1, ButtonLight::Up)),
    led!("piuio", 19, button_bit(Player::P1, ButtonLight::Down)),
    led!("piuio", 20, button_bit(Player::P1, ButtonLight::Left)),
    led!("piuio", 21, button_bit(Player::P1, ButtonLight::Right)),
    led!("piuio", 23, CabinetLight::MarqueeUpperLeft.bit()),
    led!("piuio", 24, CabinetLight::MarqueeLowerRight.bit()),
    led!("piuio", 25, CabinetLight::MarqueeLowerLeft.bit()),
    led!("piuio", 26, CabinetLight::MarqueeUpperRight.bit()),
];

/// In ascending output order, which is also the write order.
const ITGIO_OUTPUTS: [MappedOutput; 15] = [
    led!("itgio", 0, button_bit(Player::P1, ButtonLight::Right)),
    led!("itgio", 1, button_bit(Player::P1, ButtonLight::Left)),
    led!("itgio", 2, button_bit(Player::P1, ButtonLight::Down)),
    led!("itgio", 3, button_bit(Player::P1, ButtonLight::Up)),
    led!("itgio", 4, button_bit(Player::P2, ButtonLight::Right)),
    led!("itgio", 5, button_bit(Player::P2, ButtonLight::Left)),
    led!("itgio", 6, button_bit(Player::P2, ButtonLight::Down)),
    led!("itgio", 7, button_bit(Player::P2, ButtonLight::Up)),
    led!("itgio", 8, CabinetLight::MarqueeUpperLeft.bit()),
    led!("itgio", 9, CabinetLight::MarqueeLowerLeft.bit()),
    led!("itgio", 10, CabinetLight::MarqueeUpperRight.bit()),
    led!("itgio", 11, CabinetLight::MarqueeLowerRight.bit()),
    led!("itgio", 12, menu_button_bit(Player::P2, ButtonLight::Start)),
    led!("itgio", 13, menu_button_bit(Player::P1, ButtonLight::Start)),
    led!("itgio", 15, BASS),
];

const PIUIO_MAP: BoardMap = BoardMap {
    label: "PIUIO_Leds",
    led_class: "piuio",
    outputs: &PIUIO_OUTPUTS,
    lit: |state| lit_outputs(&PIUIO_OUTPUTS, state),
};

const ITGIO_MAP: BoardMap = BoardMap {
    label: "ITGIO",
    led_class: "itgio",
    outputs: &ITGIO_OUTPUTS,
    lit: |state| lit_outputs(&ITGIO_OUTPUTS, state),
};

pub struct Driver {
    map: &'static BoardMap,
    /// Outputs written at least once, one bit per `BoardMap::outputs` entry.
    written: u32,
    /// The value last written to each of those outputs.
    last_lit: u32,
    warned_missing: bool,
    warned_write: bool,
}

impl Driver {
    pub const fn piuio() -> Self {
        Self::new(&PIUIO_MAP)
    }

    pub const fn itgio() -> Self {
        Self::new(&ITGIO_MAP)
    }

    const fn new(map: &'static BoardMap) -> Self {
        Self {
            map,
            written: 0,
            last_lit: 0,
            warned_missing: false,
            warned_write: false,
        }
    }

    pub fn set(&mut self, state: &State) {
        let lit = (self.map.lit)(state);
        let mut stale = self.stale_outputs(lit);
        if stale == 0 {
            return;
        }
        if !self.has_any_output() {
            if !self.warned_missing {
                debug!(
                    "No {} Linux LED outputs found at /sys/class/leds/{}::output*/brightness",
                    self.map.label, self.map.led_class
                );
                self.warned_missing = true;
            }
            return;
        }
        self.warned_missing = false;

        while stale != 0 {
            let bit = stale & stale.wrapping_neg();
            stale ^= bit;
            let on = lit & bit != 0;
            if self.write_output(self.map.outputs[bit.trailing_zeros() as usize].path, on) {
                self.written |= bit;
                self.last_lit = (self.last_lit & !bit) | (lit & bit);
            }
        }
    }

    /// Outputs that were never written or whose last written value differs.
    const fn stale_outputs(&self, lit: u32) -> u32 {
        let mapped = (1 << self.map.outputs.len()) - 1;
        mapped & !(self.written & !(self.last_lit ^ lit))
    }

    fn has_any_output(&self) -> bool {
        self.map
            .outputs
            .iter()
            .any(|output| Path::new(output.path).exists())
    }

    fn write_output(&mut self, path: &str, on: bool) -> bool {
        let bytes = if on { ON } else { OFF };
        let result = OpenOptions::new()
            .write(true)
            .open(path)
            .and_then(|mut file| file.write_all(bytes));
        match result {
            Ok(()) => {
                self.warned_write = false;
                true
            }
            Err(e) => {
                if !self.warned_write {
                    warn!(
                        "{} Linux LED write failed at {path}: {e}. Check device permissions or udev rules.",
                        self.map.label
                    );
                    self.warned_write = true;
                }
                false
            }
        }
    }
}

#[derive(Clone, Copy)]
struct BoardMap {
    label: &'static str,
    led_class: &'static str,
    outputs: &'static [MappedOutput],
    /// `lit_outputs` specialized for this board's table.
    lit: fn(&State) -> u32,
}

#[derive(Clone, Copy)]
struct MappedOutput {
    path: &'static str,
    /// `State` bits that light this output.
    lights: u32,
}

#[inline(always)]
fn lit_outputs(outputs: &[MappedOutput], state: &State) -> u32 {
    let mut lit = 0;
    for (ix, output) in outputs.iter().enumerate() {
        lit |= u32::from(state.0 & output.lights != 0) << ix;
    }
    lit
}

#[cfg(test)]
mod tests {
    use super::*;

    fn output(map: &BoardMap, state: &State, output: usize) -> Option<bool> {
        let path = format!(
            "/sys/class/leds/{}::output{output}/brightness",
            map.led_class
        );
        let ix = map.outputs.iter().position(|entry| entry.path == path)?;
        Some((map.lit)(state) & (1 << ix) != 0)
    }

    #[test]
    fn stale_outputs_track_the_last_successful_writes() {
        let mut driver = Driver::itgio();
        let every_output = (1 << ITGIO_OUTPUTS.len()) - 1;
        assert_eq!(driver.stale_outputs(0), every_output);

        // Output 0 was written on, output 1 off, and the others failed.
        driver.written = 0b11;
        driver.last_lit = 0b01;
        assert_eq!(driver.stale_outputs(0b01), every_output & !0b11);
        assert_eq!(driver.stale_outputs(0b10), every_output);

        driver.written = every_output;
        assert_eq!(driver.stale_outputs(0b01), 0);
        assert_eq!(driver.stale_outputs(0b101), 0b100);
    }

    #[test]
    fn outputs_are_listed_in_write_order() {
        for map in [&PIUIO_MAP, &ITGIO_MAP] {
            let numbers: Vec<u32> = map
                .outputs
                .iter()
                .map(|output| {
                    let digits: String = output.path.chars().filter(char::is_ascii_digit).collect();
                    digits.parse().expect("each path has an output number")
                })
                .collect();
            assert!(numbers.is_sorted_by(|a, b| a < b), "{}", map.label);
        }
    }

    #[test]
    fn piuio_maps_dance_outputs() {
        let mut state = State::default();
        state.set_cabinet(CabinetLight::MarqueeUpperLeft, true);
        state.set_cabinet(CabinetLight::BassRight, true);
        state.set_button(Player::P1, ButtonLight::Left, true);
        state.set_button(Player::P2, ButtonLight::Down, true);
        state.set_button(Player::P1, ButtonLight::Start, true);

        let output = |ix| output(&PIUIO_MAP, &state, ix);
        assert_eq!(output(23), Some(true));
        assert_eq!(output(10), Some(true));
        assert_eq!(output(20), Some(true));
        assert_eq!(output(3), Some(true));
        assert_eq!(output(21), Some(false));
        assert_eq!(output(28), None);
    }

    #[test]
    fn itgio_maps_dance_outputs() {
        let mut state = State::default();
        state.set_cabinet(CabinetLight::BassLeft, true);
        state.set_menu_button(Player::P1, ButtonLight::Start, true);
        state.set_button(Player::P1, ButtonLight::Right, true);
        state.set_button(Player::P2, ButtonLight::Up, true);

        let output = |ix| output(&ITGIO_MAP, &state, ix);
        assert_eq!(output(15), Some(true));
        assert_eq!(output(13), Some(true));
        assert_eq!(output(12), Some(false));
        assert_eq!(output(0), Some(true));
        assert_eq!(output(7), Some(true));
        assert_eq!(output(4), Some(false));
    }
}
