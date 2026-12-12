//! A rational, absolute frame cadence for a caller-owned simulation clock.
//! The renderer never accumulates frame-relative sleeps or changes song time.
use std::time::{Duration, Instant};

#[derive(Clone, Debug)]
pub struct Cadence {
    epoch: Instant,
    rate_millihz: u64,
    tick: u64,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Deadline {
    pub target: Instant,
    pub missed_ticks: u64,
}

impl Cadence {
    /// 240_000 millihertz is 240Hz; 239_760 represents 239.76Hz.
    pub fn new(epoch: Instant, rate_millihz: u64) -> Option<Self> {
        if !(1_000..=1_000_000).contains(&rate_millihz) {
            return None;
        }
        Some(Self {
            epoch,
            rate_millihz,
            tick: 0,
        })
    }
    fn offset(&self, tick: u64) -> Duration {
        let ns = (u128::from(tick) * 1_000_000_000_000 / u128::from(self.rate_millihz))
            .min(u128::from(u64::MAX));
        Duration::from_nanos(ns as u64)
    }
    /// Advance to the next scheduled tick, not "now + period". If the caller
    /// has been preempted, report every missed cadence tick explicitly.
    pub fn next(&mut self, now: Instant) -> Deadline {
        let elapsed = now.saturating_duration_since(self.epoch).as_nanos();
        let floor =
            ((elapsed + 1) * u128::from(self.rate_millihz)).saturating_sub(1) / 1_000_000_000_000;
        let floor = floor.min(u128::from(u64::MAX)) as u64;
        let requested = self.tick.saturating_add(1);
        let next = requested.max(floor.saturating_add(1));
        self.tick = next;
        Deadline {
            target: self.epoch + self.offset(next),
            missed_ticks: next - requested,
        }
    }

    /// Inspect the next scheduled tick without advancing the cadence. This
    /// allows optional diagnostic work to be deferred when slack is low.
    pub fn next_target(&self) -> Instant {
        self.epoch + self.offset(self.tick.saturating_add(1))
    }
    /// Slew only the rendering schedule's phase. The tick count is preserved;
    /// callers must not use this epoch as their audio clock.
    pub fn adjust_phase_ns(&mut self, delta: i64) -> bool {
        let adjustment = Duration::from_nanos(delta.unsigned_abs());
        let next = if delta >= 0 {
            self.epoch.checked_add(adjustment)
        } else {
            self.epoch.checked_sub(adjustment)
        };
        if let Some(epoch) = next {
            self.epoch = epoch;
            true
        } else {
            false
        }
    }
    /// Sleep only the coarse part, then wait for the absolute deadline.
    /// The caller chooses the spin budget; this never alters system timer
    /// resolution or already sampled input/audio time.
    pub fn wait(deadline: Instant, spin_budget: Duration) -> Duration {
        let now = Instant::now();
        let remaining = deadline.saturating_duration_since(now);
        if remaining > spin_budget {
            std::thread::sleep(remaining - spin_budget);
        }
        while Instant::now() < deadline {
            core::hint::spin_loop();
        }
        Instant::now().saturating_duration_since(deadline)
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn rational_cadence_does_not_accumulate_rounding() {
        let epoch = Instant::now();
        let mut c = Cadence::new(epoch, 239_760).unwrap();
        for i in 1..=10000 {
            let d = c.next(epoch);
            assert_eq!(
                d.target - epoch,
                Duration::from_nanos((u128::from(i as u64) * 1_000_000_000_000 / 239_760) as u64)
            );
            assert_eq!(d.missed_ticks, 0);
        }
    }
    #[test]
    fn phase_slew_preserves_tick_count_and_audio_epoch() {
        let audio_epoch = Instant::now();
        let mut c = Cadence::new(audio_epoch, 240_000).unwrap();
        let first = c.next(audio_epoch);
        assert!(c.adjust_phase_ns(100_000));
        assert_eq!(
            c.next_target() - audio_epoch,
            Duration::from_nanos(8_433_333)
        );
        assert_eq!(c.next(first.target).missed_ticks, 0);
        assert!(c.adjust_phase_ns(-100_000));
        assert_eq!(
            c.next_target() - audio_epoch,
            Duration::from_nanos(12_500_000)
        );
    }
    #[test]
    fn missed_ticks_are_counted_and_do_not_shift_phase() {
        let epoch = Instant::now();
        let mut c = Cadence::new(epoch, 240_000).unwrap();
        let first = c.next(epoch);
        assert_eq!(first.target - epoch, Duration::from_nanos(4_166_666));
        let next = c.next(epoch + Duration::from_millis(20));
        assert_eq!(next.missed_ticks, 3);
        assert_eq!(next.target - epoch, Duration::from_nanos(20_833_333));
        assert_eq!(c.next_target() - epoch, Duration::from_nanos(25_000_000));
    }
}
