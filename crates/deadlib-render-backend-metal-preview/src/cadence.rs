//! A rational, absolute frame cadence for a caller-owned simulation clock.
//! The renderer never accumulates frame-relative sleeps or changes song time.
use std::time::{Duration, Instant};

#[derive(Clone, Debug)]
pub struct Cadence {
    epoch: Instant,
    rate_num: u64,
    period_num_ns: u64,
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
        Self::from_rate(epoch, rate_millihz, 1000)
    }
    /// Exact rational frequency. For a native refresh timebase, pass the
    /// clock frequency as numerator and refresh ticks as denominator.
    pub fn from_rate(epoch: Instant, rate_num: u64, rate_den: u64) -> Option<Self> {
        if rate_den == 0
            || rate_num < rate_den
            || u128::from(rate_num) > u128::from(rate_den) * 1000
        {
            return None;
        }
        Some(Self {
            epoch,
            rate_num,
            period_num_ns: rate_den.checked_mul(1_000_000_000)?,
            tick: 0,
        })
    }
    fn offset(&self, tick: u64) -> Duration {
        let ns = (u128::from(tick) * u128::from(self.period_num_ns) / u128::from(self.rate_num))
            .min(u128::from(u64::MAX));
        Duration::from_nanos(ns as u64)
    }
    /// Advance to the next scheduled tick, not "now + period". If the caller
    /// has been preempted, report every missed cadence tick explicitly.
    pub fn next(&mut self, now: Instant) -> Deadline {
        let elapsed = now.saturating_duration_since(self.epoch).as_nanos();
        let floor = (elapsed + 1)
            .saturating_mul(u128::from(self.rate_num))
            .saturating_sub(1)
            / u128::from(self.period_num_ns);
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
        #[cfg(target_os = "macos")]
        {
            // Darwin can coalesce a long timer by several milliseconds.
            // Leave a fractional guard for a second, shorter OS wait, then
            // spin only near the absolute target. This is not a QoS change.
            loop {
                let remaining = deadline.saturating_duration_since(Instant::now());
                let guard = spin_budget.max(remaining / 3);
                if remaining <= guard.saturating_add(Duration::from_micros(100)) {
                    break;
                }
                coarse_wait(deadline - guard);
            }
        }
        #[cfg(not(target_os = "macos"))]
        {
            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining > spin_budget {
                coarse_wait(deadline - spin_budget);
            }
        }
        while Instant::now() < deadline {
            core::hint::spin_loop();
        }
        Instant::now().saturating_duration_since(deadline)
    }
}
#[cfg(not(target_os = "macos"))]
fn coarse_wait(target: Instant) {
    std::thread::sleep(target.saturating_duration_since(Instant::now()));
}

// Mach waits use the same monotonic clock domain as Rust Instant on macOS.
// Only the relative interval is mapped to Mach ticks; never equate their
// opaque epochs. Avoid a drifting chain of relative OS sleeps.
#[cfg(target_os = "macos")]
fn coarse_wait(target: Instant) {
    #[repr(C)]
    struct Timebase {
        numer: u32,
        denom: u32,
    }
    unsafe extern "C" {
        fn mach_timebase_info(info: *mut Timebase) -> i32;
        fn mach_absolute_time() -> u64;
        fn mach_wait_until(deadline: u64) -> i32;
    }
    static TIMEBASE: std::sync::OnceLock<Option<(u32, u32)>> = std::sync::OnceLock::new();
    let timebase = TIMEBASE.get_or_init(|| {
        let mut b = Timebase { numer: 0, denom: 0 };
        let code = unsafe { mach_timebase_info(&mut b) };
        (code == 0 && b.numer != 0 && b.denom != 0).then_some((b.numer, b.denom))
    });
    let Some((numer, denom)) = *timebase else {
        std::thread::sleep(target.saturating_duration_since(Instant::now()));
        return;
    };
    let now = unsafe { mach_absolute_time() };
    let remaining = target.saturating_duration_since(Instant::now());
    let ticks = (remaining.as_nanos().saturating_mul(u128::from(denom)))
        .div_ceil(u128::from(numer))
        .min(u128::from(u64::MAX)) as u64;
    let _ = unsafe { mach_wait_until(now.saturating_add(ticks)) };
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn native_rational_rate_matches_clock_ticks() {
        let epoch = Instant::now();
        let mut c = Cadence::from_rate(epoch, 10_000_000, 41_667).unwrap();
        for i in 1..=100_000 {
            assert_eq!(
                c.next(epoch).target - epoch,
                Duration::from_nanos(i * 4_166_700)
            );
        }
        assert!(Cadence::from_rate(epoch, 1, 0).is_none());
        assert!(Cadence::from_rate(epoch, 1001, 1).is_none());
    }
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
