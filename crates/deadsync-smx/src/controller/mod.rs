//! Internal StepManiaX controller. Protocol and manager adapted from
//! rustmaniax-sdk 2.1.1 (c175102541545fe03c0ae3f8407ed9e803a94226).
//! Copyright 2026 Fernando Chorney. See LICENSE-rustmaniax.
mod config;
mod connection;
mod device;
mod error;
mod lights;
mod manager;
mod profile;
mod protocol;
mod recorder;

#[cfg(test)]
mod test_helpers;

// Core types.
pub use config::{PackedSensorSettings, SmxConfig};
pub use device::{SensorTestData, SensorTestMode, SmxEvent, SmxInfo, UpdateReason};
pub use error::SmxError;
pub use manager::{PanelTestMode, SmxManager};

// Lights and animation.
pub use lights::prepare_upload;
pub use lights::{LightsType, UploadCommand, UploadData};

// Connection layer (for custom HID backends or testing).
#[cfg(test)]
pub(super) use connection::NativeEnumerator;
pub use connection::{CommandCallback, HidDevice, HidDeviceInfo, HidEnumerator};

pub(super) use protocol::{
    BYTES_PER_PAD_25, NUM_PANELS, PLATFORM_STRIP_LEDS, SMX_USB_PRODUCT_ID, SMX_USB_VENDOR_ID,
};
