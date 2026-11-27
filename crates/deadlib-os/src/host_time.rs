//! The host clock in nanoseconds: `QueryPerformanceCounter` on Windows, and the
//! monotonic `Instant` clock measured from the first use elsewhere.

use std::sync::LazyLock;
use std::time::Instant;

static HOST_EPOCH: LazyLock<Instant> = LazyLock::new(Instant::now);

/// Fixes the epoch now, so that later readings measure from process start.
#[inline(always)]
pub fn init() {
    let _ = *HOST_EPOCH;
}

/// Host nanoseconds of an `Instant`, measured from the epoch.
#[inline(always)]
#[must_use]
pub fn instant_nanos(at: Instant) -> u64 {
    at.checked_duration_since(*HOST_EPOCH)
        .map(|delta| delta.as_nanos().min(u128::from(u64::MAX - 1)) as u64)
        .unwrap_or(0)
}

/// The current host time in nanoseconds.
#[inline(always)]
#[must_use]
pub fn now_nanos() -> u64 {
    platform_now_nanos()
}

#[cfg(windows)]
#[inline(always)]
fn platform_now_nanos() -> u64 {
    current_qpc_nanos().unwrap_or(0)
}

#[cfg(unix)]
#[inline(always)]
fn platform_now_nanos() -> u64 {
    instant_nanos(Instant::now())
}

#[cfg(windows)]
pub use qpc::{current_qpc_nanos, qpc_ticks_to_nanos};

#[cfg(windows)]
mod qpc {
    use std::sync::LazyLock;

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn QueryPerformanceCounter(count: *mut i64) -> i32;
        fn QueryPerformanceFrequency(frequency: *mut i64) -> i32;
    }

    pub(super) static FREQUENCY_HZ: LazyLock<Option<u64>> = LazyLock::new(|| {
        let mut hz = 0i64;
        // SAFETY: the call writes one `i64` into a live local and keeps no pointer.
        let ok = unsafe { QueryPerformanceFrequency(&mut hz) } != 0;
        u64::try_from(hz).ok().filter(|hz| ok && *hz > 0)
    });

    /// Nanoseconds for a QPC tick count, or `None` when QPC is unavailable.
    #[inline(always)]
    #[must_use]
    pub fn qpc_ticks_to_nanos(ticks: u64) -> Option<u64> {
        let hz = (*FREQUENCY_HZ)?;
        ((u128::from(ticks) * 1_000_000_000) / u128::from(hz))
            .try_into()
            .ok()
    }

    /// The current QPC time in nanoseconds.
    #[inline(always)]
    #[must_use]
    pub fn current_qpc_nanos() -> Option<u64> {
        let mut ticks = 0i64;
        // SAFETY: the call writes one `i64` into a live local and keeps no pointer.
        if unsafe { QueryPerformanceCounter(&mut ticks) } == 0 {
            return None;
        }
        qpc_ticks_to_nanos(u64::try_from(ticks).ok()?)
    }
}

#[cfg(test)]
mod tests {
    use super::{init, instant_nanos, now_nanos};
    use std::time::{Duration, Instant};

    #[test]
    fn host_clock_advances_with_instants() {
        init();
        let before = now_nanos();
        let at = Instant::now();
        std::thread::sleep(Duration::from_millis(2));
        let after = now_nanos();
        assert!(after > before, "{before} -> {after}");
        assert!(instant_nanos(at + Duration::from_millis(1)) > instant_nanos(at));
    }

    #[cfg(windows)]
    #[test]
    fn qpc_conversion_matches_wide_arithmetic() {
        let hz = (*super::qpc::FREQUENCY_HZ).expect("QPC frequency");
        for ticks in [0, 1, hz - 1, hz, hz + 1, u64::MAX / 1_000_000_000] {
            let expected = u64::try_from(u128::from(ticks) * 1_000_000_000 / u128::from(hz)).ok();
            assert_eq!(super::qpc_ticks_to_nanos(ticks), expected);
        }
        assert!(super::current_qpc_nanos().is_some());
    }
}
