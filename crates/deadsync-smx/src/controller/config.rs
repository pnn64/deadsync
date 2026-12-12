/// Packed sensor settings for a single panel.
#[derive(Clone, Copy, Debug, Default)]
#[repr(C, packed)]
pub struct PackedSensorSettings {
    pub load_cell_low_threshold: u8,
    pub load_cell_high_threshold: u8,
    pub fsr_low_threshold: [u8; 4],
    pub fsr_high_threshold: [u8; 4],
    pub combined_low_threshold: u16,
    pub combined_high_threshold: u16,
    pub reserved: u16,
}

/// Configuration state for an SMX device (250 bytes, matches firmware layout).
#[derive(Clone, Copy, Debug, Default)]
#[repr(C, packed)]
pub struct SmxConfig {
    pub master_version: u8,
    pub config_version: u8,
    pub flags: u8,
    pub debounce_nodelay_ms: u16,
    pub debounce_delay_ms: u16,
    pub panel_debounce_us: u16,
    pub auto_calibration_max_deviation: u8,
    pub bad_sensor_minimum_delay_seconds: u8,
    pub auto_calibration_averages_per_update: u16,
    pub auto_calibration_samples_per_average: u16,
    pub auto_calibration_max_tare: u16,
    pub enabled_sensors: [u8; 5],
    pub auto_lights_timeout: u8,
    pub step_color: [u8; 27],
    pub platform_strip_color: [u8; 3],
    pub auto_light_panel_mask: u16,
    pub panel_rotation: u8,
    pub panel_settings: [PackedSensorSettings; 9],
    pub pre_details_delay_ms: u8,
    pub padding: [u8; 32],
    pub padding2: [u8; 17],
}

const CONFIG_BYTES: usize = 250;
const _: () = {
    assert!(size_of::<PackedSensorSettings>() == 16);
    assert!(size_of::<SmxConfig>() == CONFIG_BYTES);
    assert!(align_of::<SmxConfig>() == 1);
};

impl SmxConfig {
    pub(crate) const fn is_fsr(&self) -> bool {
        self.flags & 0x02 != 0
    }

    pub(super) fn as_bytes(&self) -> &[u8; CONFIG_BYTES] {
        // SAFETY: both packed structs consist solely of unsigned integers and
        // arrays, with no implicit padding. Every byte is initialized.
        unsafe { &*std::ptr::from_ref(self).cast() }
    }

    #[inline]
    pub(super) fn update_from_wire(&mut self, payload: &[u8]) {
        let n = payload.len().min(CONFIG_BYTES);
        // SAFETY: every bit pattern is valid in this packed wire layout.
        // Partial responses leave the previous config tail intact.
        let bytes: &mut [u8; CONFIG_BYTES] = unsafe { &mut *std::ptr::from_mut(self).cast() };
        bytes[..n].copy_from_slice(&payload[..n]);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn wire_round_trip_includes_reserved_bytes_and_unknown_flags() {
        let mut config = SmxConfig::default();
        for flags in 0..=255u8 {
            let mut raw = std::array::from_fn::<_, CONFIG_BYTES, _>(|i| i as u8 ^ flags);
            raw[2] = flags;
            config.update_from_wire(&raw);
            assert_eq!(config.is_fsr(), flags & 2 != 0);
            assert_eq!(*config.as_bytes(), raw);
            config.update_from_wire(&[42]);
            raw[0] = 42;
            assert_eq!(*config.as_bytes(), raw);
        }
    }
}
