//! Compare the actual migrated device codecs to their pre-migration Serde schemas.
#![cfg(feature = "device-schemas")]
#![allow(dead_code)]

use deadlib_serialize::json::{self, Decode, Encode};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
mod protocol {
    pub const SENSORS: usize = 16;
    pub const ADC_MAX: u16 = 4095;
}
#[path = "../../../crates/deadsync-reflex/src/config.rs"]
mod reflex;
#[path = "device_schemas/teej.rs"]
mod teej;

// Reference-only snapshots of the schemas before the migration.
mod old_reflex {
    use super::*;
    use protocol::SENSORS;
    #[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
    #[serde(rename_all = "snake_case")]
    pub enum LightMode {
        Off,
        #[default]
        Input,
        Chart,
        Judgment,
    }
    #[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize)]
    #[serde(default, deny_unknown_fields)]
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
    #[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize)]
    #[serde(default, deny_unknown_fields)]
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
}
mod old_teej {
    use super::*;
    fn yes() -> bool {
        true
    }
    #[derive(Clone, Copy, Debug, Default, Deserialize, Serialize, PartialEq, Eq)]
    #[serde(rename_all = "snake_case")]
    pub enum Protocol {
        #[default]
        Auto,
        Modern,
        Legacy,
    }
    #[derive(Debug, Deserialize, Serialize)]
    #[serde(default, deny_unknown_fields)]
    pub struct Config {
        pub auto_detect: bool,
        /// Once a USB serial is known to be duplicated, never restore a shared
        /// serial-keyed profile even when only one of those boards is plugged in.
        #[serde(skip_serializing_if = "Vec::is_empty")]
        pub ambiguous_serials: Vec<String>,
        pub devices: Vec<DeviceConfig>,
    }
    impl Default for Config {
        fn default() -> Self {
            Self {
                auto_detect: true,
                ambiguous_serials: Vec::new(),
                devices: Vec::new(),
            }
        }
    }
    #[derive(Clone, Debug, Deserialize, Serialize)]
    #[serde(default, deny_unknown_fields)]
    pub struct DeviceConfig {
        /// Generated from USB serial identity, or the port if no unique serial exists.
        pub id: Option<String>,
        /// Explicit ports also support custom USB IDs and serial adapters.
        pub port: Option<String>,
        pub name: Option<String>,
        pub protocol: Protocol,
        /// Zero-based firmware indices. Omitted sensors remain individually editable.
        pub groups: Vec<Vec<usize>>,
        /// Only confirmed threshold writes are recorded. Empty means read the board.
        pub thresholds: Vec<u16>,
        #[serde(default = "yes")]
        pub save_to_board: bool,
    }
    impl Default for DeviceConfig {
        fn default() -> Self {
            Self {
                id: None,
                port: None,
                name: None,
                protocol: Protocol::Auto,
                groups: Vec::new(),
                thresholds: Vec::new(),
                save_to_board: true,
            }
        }
    }
}

fn same<A: serde::de::DeserializeOwned + Serialize, B: for<'a> Decode<'a> + Encode>(input: &[u8]) {
    match (
        serde_json::from_slice::<A>(input),
        json::decode_slice::<B>(input),
    ) {
        (Ok(a), Ok(b)) => {
            assert_eq!(serde_json::to_vec(&a).unwrap(), json::to_vec(&b));
            assert_eq!(
                serde_json::to_vec_pretty(&a).unwrap(),
                json::to_vec_pretty(&b)
            );
        }
        (Err(a), Err(b)) => {
            assert_eq!(
                a.to_string(),
                b.to_string(),
                "{:?}",
                String::from_utf8_lossy(input)
            );
            assert_eq!(
                (a.line(), a.column(), a.is_data(), a.is_eof(), a.is_syntax()),
                (b.line(), b.column(), b.is_data(), b.is_eof(), b.is_syntax())
            );
        }
        (a, b) => panic!(
            "decode outcome differs for {:?}: reference ok={}, native ok={}",
            String::from_utf8_lossy(input),
            a.is_ok(),
            b.is_ok()
        ),
    }
}

#[test]
fn reflex_schema() {
    for text in [
        "{}",
        "[]",
        "[false]",
        r#"[true,[true,false],["a"],{"x":[1]}]"#,
        r#"{"devices":{"x":{"lights":"off"},"y":{"lights":"chart"},"z":{"lights":{"judgment":null}}}}"#,
        r#"{"devices":{"x":{"brightness":256}}}"#,
        r#"{"devices":{"x":{"press":[1]}}}"#,
        r#"{"devices":{"x":{},"x":{"enabled":false}}}"#,
        r#"{"devices":{"x":{"bogus":0}}}"#,
        r#"{"devices":{"x":{"lights":"bogus"}}}"#,
        r#"{"devices":{"x":{"lights":{"off":true}}}}"#,
        r#"{"devices":{"x":{"baseline":null}}}"#,
        r#"{"devices":{"x":[]}}"#,
        r#"{"enabled":false,"enabled":true}"#,
        r#"{"enabled":null}"#,
        r#"{"unknown""#,
        r#"{"\u0065nabled":true}"#,
        r#"{"ambiguous_serials":["café","a\n"]}"#,
    ] {
        same::<old_reflex::Config, reflex::Config>(text.as_bytes());
    }
    let mut config = reflex::Config::default();
    config.devices.insert(
        "café 🎵".into(),
        reflex::DeviceConfig {
            baseline: Some([1024; 16]),
            ..Default::default()
        },
    );
    let bytes = json::to_vec_pretty(&config);
    for end in 0..=bytes.len() {
        same::<old_reflex::Config, reflex::Config>(&bytes[..end]);
    }
}

#[test]
fn teejusb_schema() {
    for text in [
        "{}",
        "[]",
        "[false]",
        r#"[false,["a"],[["id","COM2"]]]"#,
        r#"{"devices":[{"id":"a","protocol":"legacy"},{"port":"COM2","protocol":{"modern":null}},{"id":"b","protocol":"auto"}]}"#,
        r#"{"ambiguous_serials":[],"devices":[{"save_to_board":false}]}"#,
        r#"{"devices":[{"thresholds":[0,1023,65535,65536]}]}"#,
        r#"{"devices":[{"unknown":true}]}"#,
        r#"{"devices":[{"id":"a","id":"b"}]}"#,
        r#"{"devices":[{"protocol":"bogus"}]}"#,
        r#"{"devices":[{"groups":[[0,1],[2]]}]}"#,
        r#"{"auto_detect":null}"#,
        r#"{"devices":[{"save_to_board":null}]}"#,
        r#"{"unknown""#,
        r#"{"\u0061uto_detect":true}"#,
    ] {
        same::<old_teej::Config, teej::config::Config>(text.as_bytes());
    }
    let text = r#"{"auto_detect":false,"ambiguous_serials":["café"],"devices":[{"id":"serial","port":"COM2","name":"🎵","protocol":"modern","groups":[[0,1],[2]],"thresholds":[1,30,1023],"save_to_board":false}]}"#;
    for end in 0..=text.len() {
        same::<old_teej::Config, teej::config::Config>(&text.as_bytes()[..end]);
    }
}
