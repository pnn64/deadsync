//! Kernel input timestamps. evdev stamps events in `CLOCK_MONOTONIC`, the host
//! clock, so an event's host time is its `timeval` as is. The receipt sample
//! only rejects implausible stamps, such as `CLOCK_REALTIME` ones from a device
//! that kept the default clock, and places the UI `Instant`.

use deadlib_platform::host_time::timeval_nanos;
use std::time::{Duration, Instant};

const EVENT_STALE_TOLERANCE_NS: u64 = 5_000_000_000;
const EVENT_FUTURE_TOLERANCE_NS: u64 = 50_000_000;

/// When a batch of events was read, in both clocks.
#[derive(Clone, Copy, Debug)]
pub struct EventTimeSample {
    pub instant: Instant,
    pub host_nanos: u64,
}

#[derive(Clone, Copy, Debug)]
pub struct EventTimeCache {
    sec: i64,
    usec: i64,
    mapped: Option<(Instant, u64)>,
}

impl EventTimeCache {
    #[inline(always)]
    #[must_use]
    pub const fn new() -> Self {
        Self {
            sec: 0,
            usec: 0,
            mapped: None,
        }
    }

    #[inline(always)]
    pub fn event_time(&mut self, sample: EventTimeSample, sec: i64, usec: i64) -> (Instant, u64) {
        if self.sec == sec
            && self.usec == usec
            && let Some(mapped) = self.mapped
        {
            return mapped;
        }
        let mapped = event_time(sample, sec, usec);
        self.sec = sec;
        self.usec = usec;
        self.mapped = Some(mapped);
        mapped
    }
}

impl Default for EventTimeCache {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(any(target_os = "linux", target_os = "freebsd"))]
#[inline(always)]
pub fn receipt_time(now_nanos: impl FnOnce() -> u64) -> EventTimeSample {
    let instant = Instant::now();
    EventTimeSample {
        instant,
        host_nanos: now_nanos(),
    }
}

/// The event's host time, and its `Instant` for UI tracing. Falls back to
/// the receipt time when the stamp is malformed or implausibly far from it.
#[inline(always)]
#[must_use]
pub fn event_time(sample: EventTimeSample, sec: i64, usec: i64) -> (Instant, u64) {
    let receipt = (sample.instant, sample.host_nanos);
    if !(0..1_000_000).contains(&usec) {
        return receipt;
    }
    let Some(event_nanos) = timeval_nanos(sec, usec) else {
        return receipt;
    };
    let instant = if event_nanos >= sample.host_nanos {
        let lead = event_nanos - sample.host_nanos;
        if lead > EVENT_FUTURE_TOLERANCE_NS {
            return receipt;
        }
        sample.instant.checked_add(Duration::from_nanos(lead))
    } else {
        let age = sample.host_nanos - event_nanos;
        if age > EVENT_STALE_TOLERANCE_NS {
            return receipt;
        }
        sample.instant.checked_sub(Duration::from_nanos(age))
    };
    instant.map_or(receipt, |instant| (instant, event_nanos))
}

#[cfg(test)]
mod tests {
    use super::*;

    const RECEIPT_NANOS: u64 = 42_000_000_000;

    fn sample(instant: Instant) -> EventTimeSample {
        EventTimeSample {
            instant,
            host_nanos: RECEIPT_NANOS,
        }
    }

    #[test]
    fn event_time_is_the_kernel_timestamp() {
        let base = Instant::now();
        let (timestamp, host_nanos) = event_time(sample(base), 41, 997_500);
        assert_eq!(host_nanos, 41_997_500_000);
        assert_eq!(timestamp, base - Duration::from_micros(2_500));
        let (timestamp, host_nanos) = event_time(sample(base), 42, 800);
        assert_eq!(host_nanos, 42_000_800_000);
        assert_eq!(timestamp, base + Duration::from_micros(800));
    }

    #[test]
    fn queued_event_keeps_its_kernel_time_across_receipt_delays() {
        let captured = Instant::now();
        let event_nanos = 41_997_500_000;
        for delay_ns in [0, 2_500_000, 40_000_000, 250_000_000] {
            let receipt = EventTimeSample {
                instant: captured + Duration::from_nanos(delay_ns),
                host_nanos: event_nanos + delay_ns,
            };
            assert_eq!(event_time(receipt, 41, 997_500), (captured, event_nanos));
        }
    }

    #[test]
    fn event_time_falls_back_when_kernel_time_is_implausible() {
        let base = Instant::now();
        // A `CLOCK_REALTIME` stamp is decades ahead of the monotonic clock.
        assert_eq!(
            event_time(sample(base), 1_764_000_000, 0),
            (base, RECEIPT_NANOS)
        );
    }

    #[test]
    fn event_time_preserves_tolerance_boundaries() {
        let base = Instant::now();
        for (sec, usec, expected_delta_us) in [
            (36, 999_999, None), // More than five seconds stale: receipt time.
            (37, 0, Some(-5_000_000)),
            (37, 1, Some(-4_999_999)),
            (41, 999_999, Some(-1)),
            (42, 0, Some(0)),
            (42, 1, Some(1)),
            (42, 49_999, Some(49_999)),
            (42, 50_000, Some(50_000)),
            (42, 50_001, None), // More than 50 milliseconds future: receipt time.
            (-1, 0, None),
            (42, -1, None),
            (42, 1_000_000, None),
        ] {
            let expected = expected_delta_us.map_or((base, RECEIPT_NANOS), |delta_us: i64| {
                let duration = Duration::from_micros(delta_us.unsigned_abs());
                let instant = if delta_us < 0 {
                    base - duration
                } else {
                    base + duration
                };
                let nanos = i128::from(RECEIPT_NANOS) + i128::from(delta_us) * 1_000;
                (instant, nanos as u64)
            });
            assert_eq!(
                event_time(sample(base), sec, usec),
                expected,
                "kernel timestamp {sec}:{usec}"
            );
        }
    }

    #[test]
    fn event_time_handles_extreme_clock_values() {
        let base = Instant::now();
        let event_nanos = u64::MAX / 1_000 * 1_000;
        let sec = (event_nanos / 1_000_000_000) as i64;
        let usec = (event_nanos % 1_000_000_000 / 1_000) as i64;
        let late = EventTimeSample {
            instant: base,
            host_nanos: event_nanos - 20_000_000,
        };
        assert_eq!(
            event_time(late, sec, usec),
            (base + Duration::from_millis(20), event_nanos)
        );
        let early = EventTimeSample {
            instant: base,
            host_nanos: u64::MAX,
        };
        assert_eq!(
            event_time(early, sec, usec),
            (base - Duration::from_nanos(u64::MAX - event_nanos), event_nanos)
        );
        // Past `u64` nanoseconds: receipt time.
        assert_eq!(event_time(early, i64::MAX, 0), (base, u64::MAX));
    }

    #[test]
    fn event_time_cache_matches_uncached_mapping() {
        let base = Instant::now();
        let mut cache = EventTimeCache::new();
        for (sec, usec) in [
            (41, 997_500),
            (41, 997_500),
            (42, 1_000),
            (42, 1_000),
            (-1, 0),
            (-1, 0),
            (42, 1_000_000),
            (42, 1_000_000),
        ] {
            assert_eq!(
                cache.event_time(sample(base), sec, usec),
                event_time(sample(base), sec, usec)
            );
        }
    }
}
