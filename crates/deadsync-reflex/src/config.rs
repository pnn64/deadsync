use crate::protocol::{ADC_MAX, SENSORS};
use deadlib_serialize::{
    json::{self, Decode, DecodeResult, Encode, Reader, Writer},
    json_decode_default, json_field,
};
use std::{collections::BTreeMap, path::Path};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum LightMode {
    Off,
    #[default]
    Input,
    Chart,
    Judgment,
}

impl LightMode {
    pub const fn next(self) -> Self {
        match self {
            Self::Off => Self::Input,
            Self::Input => Self::Chart,
            Self::Chart => Self::Judgment,
            Self::Judgment => Self::Off,
        }
    }
    pub const fn label(self) -> &'static str {
        match self {
            Self::Off => "Off",
            Self::Input => "Input",
            Self::Chart => "Chart",
            Self::Judgment => "Judgment",
        }
    }
}

impl Encode for LightMode {
    fn encode<const PRETTY: bool>(&self, writer: &mut Writer<'_, PRETTY>) {
        writer.string(match self {
            Self::Off => "off",
            Self::Input => "input",
            Self::Chart => "chart",
            Self::Judgment => "judgment",
        });
    }
}

impl<'a> Decode<'a> for LightMode {
    fn decode<const UTF8: bool>(reader: &mut Reader<'a, UTF8>) -> DecodeResult<Self> {
        reader.unit_enum(&["off", "input", "chart", "judgment"], |name| match name {
            "off" => Some(Self::Off),
            "input" => Some(Self::Input),
            "chart" => Some(Self::Chart),
            "judgment" => Some(Self::Judgment),
            _ => None,
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DeviceConfig {
    /// Zero-based player slot, independent of USB enumeration order.
    pub player: usize,
    pub enabled: bool,
    pub baseline: Option<[u16; SENSORS]>,
    pub press: [u16; SENSORS],
    pub release: [u16; SENSORS],
    pub sensors_enabled: [bool; SENSORS],
    pub brightness: u8,
    pub lights: LightMode,
}
impl Default for DeviceConfig {
    fn default() -> Self {
        Self {
            player: 0,
            enabled: true,
            baseline: None,
            press: [30; SENSORS],
            release: [25; SENSORS],
            sensors_enabled: [true; SENSORS],
            brightness: 40,
            lights: LightMode::Input,
        }
    }
}

json_decode_default!(DeviceConfig, "DeviceConfig", {
    player => "player", enabled => "enabled", baseline => "baseline",
    press => "press", release => "release", sensors_enabled => "sensors_enabled",
    brightness => "brightness", lights => "lights",
});

impl Encode for DeviceConfig {
    fn encode<const PRETTY: bool>(&self, writer: &mut Writer<'_, PRETTY>) {
        writer.object(|object| {
            object.field_name(json_field!("player"), &self.player);
            object.field_name(json_field!("enabled"), &self.enabled);
            object.field_name(json_field!("baseline"), &self.baseline);
            object.field_name(json_field!("press"), &self.press);
            object.field_name(json_field!("release"), &self.release);
            object.field_name(json_field!("sensors_enabled"), &self.sensors_enabled);
            object.field_name(json_field!("brightness"), &self.brightness);
            object.field_name(json_field!("lights"), &self.lights);
        });
    }
}
impl DeviceConfig {
    pub fn validate(&self) -> Result<(), String> {
        if self.player > 1 || self.brightness > 100 {
            return Err("invalid RE:Flex player or brightness".into());
        }
        if self
            .baseline
            .is_some_and(|v| v.iter().any(|&v| v > ADC_MAX))
        {
            return Err("invalid RE:Flex baseline".into());
        }
        for i in 0..SENSORS {
            if self.press[i] > ADC_MAX || self.release[i] >= self.press[i] {
                return Err(format!(
                    "RE:Flex sensor {} requires 0 <= release < press <= 4095",
                    i + 1
                ));
            }
        }
        Ok(())
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Config {
    pub enabled: bool,
    pub mapping_initialized: [bool; 2],
    pub ambiguous_serials: Vec<String>,
    pub devices: BTreeMap<String, DeviceConfig>,
}
impl Default for Config {
    fn default() -> Self {
        Self {
            enabled: true,
            mapping_initialized: [false; 2],
            ambiguous_serials: Vec::new(),
            devices: BTreeMap::new(),
        }
    }
}

json_decode_default!(Config, "Config", {
    enabled => "enabled", mapping_initialized => "mapping_initialized",
    ambiguous_serials => "ambiguous_serials", devices => "devices",
});

impl Encode for Config {
    fn encode<const PRETTY: bool>(&self, writer: &mut Writer<'_, PRETTY>) {
        writer.object(|object| {
            object.field_name(json_field!("enabled"), &self.enabled);
            object.field_name(
                json_field!("mapping_initialized"),
                &self.mapping_initialized,
            );
            object.field_name(json_field!("ambiguous_serials"), &self.ambiguous_serials);
            object.field_name(json_field!("devices"), &self.devices);
        });
    }
}
impl Config {
    pub fn load(path: &Path) -> Result<Self, String> {
        let bytes = match std::fs::read(path) {
            Ok(b) => b,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Self::default()),
            Err(e) => return Err(e.to_string()),
        };
        let config: Self = json::decode_slice(&bytes).map_err(|e| e.to_string())?;
        for (serial, device) in &config.devices {
            if serial.trim().is_empty() {
                return Err("empty RE:Flex serial".into());
            }
            device.validate()?;
        }
        Ok(config)
    }
    pub fn save(&self, path: &Path) -> Result<(), String> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
        let bytes = json::to_vec_pretty(self);
        deadlib_platform::atomic_write::write_atomic(path, &bytes).map_err(|e| e.to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn native_config_wire_format_round_trips() {
        let mut config = Config::default();
        assert_eq!(
            json::to_string(&config),
            r#"{"enabled":true,"mapping_initialized":[false,false],"ambiguous_serials":[],"devices":{}}"#
        );
        assert_eq!(json::decode_str::<Config>("{}").unwrap(), config);
        assert_eq!(json::decode_str::<Config>("[]").unwrap(), config);
        config.ambiguous_serials = vec!["CHIP\"123".into(), "café\n".into()];
        for (i, mode) in [
            LightMode::Off,
            LightMode::Input,
            LightMode::Chart,
            LightMode::Judgment,
        ]
        .into_iter()
        .enumerate()
        {
            config.devices.insert(
                format!("chip{i} 🎵"),
                DeviceConfig {
                    baseline: Some([1000; SENSORS]),
                    lights: mode,
                    ..DeviceConfig::default()
                },
            );
        }
        let output = json::to_vec_pretty(&config);
        assert_eq!(json::decode_slice::<Config>(&output).unwrap(), config);
    }
    #[cfg(feature = "reference-tests")]
    #[test]
    fn settings_round_trip_and_invalid_settings_are_preserved() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("save/reflex.json");
        let mut c = Config::load(&path).unwrap();
        c.devices.insert(
            "CHIP123".into(),
            DeviceConfig {
                player: 1,
                baseline: Some([1000; 16]),
                ..Default::default()
            },
        );
        c.save(&path).unwrap();
        assert_eq!(Config::load(&path).unwrap().devices, c.devices);
        std::fs::write(&path, "broken").unwrap();
        assert!(Config::load(&path).is_err());
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "broken");
        let mut d = DeviceConfig::default();
        d.release[1] = d.press[1];
        assert!(d.validate().is_err());
    }
}
