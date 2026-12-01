//! Correlate submitted shared-mode frames with the device's stream clock.

pub(super) struct SharedPlaybackClock {
    sample_rate: u32,
    frequency: u64,
    submitted_frames: u64,
}

impl SharedPlaybackClock {
    pub(super) fn new(sample_rate: u32, frequency: u64) -> Result<Self, &'static str> {
        if sample_rate == 0 || frequency == 0 {
            return Err("WASAPI shared clock has a zero rate or frequency");
        }
        Ok(Self {
            sample_rate,
            frequency,
            submitted_frames: 0,
        })
    }

    pub(super) fn submitted(&mut self, frames: u32) {
        self.submitted_frames = self.submitted_frames.saturating_add(u64::from(frames));
    }

    pub(super) fn anchor_nanos(&self, position: u64, qpc_hns: u64) -> u64 {
        let submitted_ns =
            u128::from(self.submitted_frames) * 1_000_000_000 / u128::from(self.sample_rate);
        let played_ns = u128::from(position) * 1_000_000_000 / u128::from(self.frequency);
        // QPC and device position describe the same instant. Subtract the
        // device time after adding QPC so a negative stream offset remains
        // signed in effect, rather than silently being clamped to "now".
        // Integer conversion also retains small deltas after long playback.
        (u128::from(qpc_hns) * 100 + submitted_ns)
            .saturating_sub(played_ns)
            .min(u128::from(u64::MAX - 1)) as u64
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shared_anchor_accounts_for_device_pipeline_in_its_reported_units() {
        for (frequency, position) in [(48_000, 1_536), (384_000, 12_288)] {
            let mut clock = SharedPlaybackClock::new(48_000, frequency).unwrap();
            clock.submitted(1_024);
            clock.submitted(1_024);
            // The first queued frame follows 512 unplayed frames, including
            // audio which the engine has already removed from client padding.
            assert_eq!(clock.anchor_nanos(position, 10_000_000), 1_010_666_666);
        }
    }

    #[test]
    fn shared_anchor_preserves_negative_offsets_and_saturates_only_host_time() {
        let mut clock = SharedPlaybackClock::new(48_000, 48_000).unwrap();
        clock.submitted(120);
        assert_eq!(clock.anchor_nanos(240, 10_000_000), 997_500_000);
        assert_eq!(clock.anchor_nanos(240, 0), 0);
        assert_eq!(clock.anchor_nanos(0, u64::MAX), u64::MAX - 1);
    }

    #[test]
    fn long_stream_correlation_keeps_small_frame_differences() {
        let clock = SharedPlaybackClock {
            sample_rate: 48_000,
            frequency: 48_000,
            submitted_frames: (1 << 53) + 123,
        };
        assert_eq!(
            clock.anchor_nanos(clock.submitted_frames - 48_000, 10_000_000),
            2_000_000_000
        );
    }

    #[test]
    fn each_initialized_client_starts_a_new_submission_origin() {
        let mut previous = SharedPlaybackClock::new(48_000, 48_000).unwrap();
        previous.submitted(48_000);
        let next = SharedPlaybackClock::new(48_000, 48_000).unwrap();
        assert_eq!(previous.anchor_nanos(0, 10_000_000), 2_000_000_000);
        assert_eq!(next.anchor_nanos(0, 10_000_000), 1_000_000_000);
        assert!(SharedPlaybackClock::new(0, 48_000).is_err());
        assert!(SharedPlaybackClock::new(48_000, 0).is_err());
    }
}
