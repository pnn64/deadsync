//! The host clock: the operating system's monotonic clock in integer
//! nanoseconds. It is `QueryPerformanceCounter` on Windows, `CLOCK_MONOTONIC`
//! on Linux and FreeBSD, and `mach_absolute_time` on macOS. Audio and input
//! devices timestamp in these clocks, so their times convert by unit
//! arithmetic alone, with no sampled offsets. `Instant` is the same clock on
//! every platform, but it hides the raw value; it is for UI only.

/// The current host time in nanoseconds.
#[inline(always)]
#[must_use]
pub fn now_nanos() -> u64 {
    platform::now_nanos()
}

/// Host nanoseconds of a `timespec` in the host clock (`CLOCK_MONOTONIC`).
/// The fields are C `long`s, narrower than `i64` on 32-bit targets.
#[inline(always)]
#[must_use]
pub fn timespec_nanos(seconds: impl Into<i64>, nanoseconds: impl Into<i64>) -> Option<u64> {
    let seconds = u64::try_from(seconds.into()).ok()?;
    let nanoseconds = u64::try_from(nanoseconds.into()).ok()?;
    seconds.checked_mul(1_000_000_000)?.checked_add(nanoseconds)
}

/// Host nanoseconds of a `timeval` in the host clock (`CLOCK_MONOTONIC`).
#[inline(always)]
#[must_use]
pub fn timeval_nanos(seconds: impl Into<i64>, microseconds: impl Into<i64>) -> Option<u64> {
    timespec_nanos(seconds, microseconds.into().checked_mul(1_000)?)
}

#[cfg(windows)]
pub use platform::{current_qpc_nanos, qpc_ticks_to_nanos};

#[cfg(target_os = "macos")]
pub use platform::mach_ticks_to_nanos;

#[cfg(all(unix, not(target_os = "macos")))]
pub use platform::CLOCK_ID;

#[cfg(windows)]
mod platform {
    use std::sync::LazyLock;

    #[cfg_attr(
        target_arch = "x86",
        link(
            name = "kernel32.dll",
            kind = "raw-dylib",
            modifiers = "+verbatim",
            import_name_type = "undecorated"
        )
    )]
    #[cfg_attr(
        not(target_arch = "x86"),
        link(name = "kernel32.dll", kind = "raw-dylib", modifiers = "+verbatim")
    )]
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

    #[inline(always)]
    pub(super) fn now_nanos() -> u64 {
        // QPC cannot fail on Windows XP and later.
        current_qpc_nanos().unwrap_or(0)
    }
}

#[cfg(target_os = "macos")]
mod platform {
    use std::sync::LazyLock;

    #[repr(C)]
    struct TimebaseInfo {
        numer: u32,
        denom: u32,
    }

    unsafe extern "C" {
        fn mach_absolute_time() -> u64;
        fn mach_timebase_info(info: *mut TimebaseInfo) -> i32;
    }

    /// `(numer, denom)` of the mach timebase; 1/1 on Intel, 125/3 on Apple silicon.
    pub(super) static TIMEBASE: LazyLock<(u32, u32)> = LazyLock::new(|| {
        let mut info = TimebaseInfo { numer: 0, denom: 0 };
        // SAFETY: the call writes one `mach_timebase_info` into a live local.
        let ok = unsafe { mach_timebase_info(&mut info) } == 0;
        if ok && info.numer != 0 && info.denom != 0 {
            (info.numer, info.denom)
        } else {
            (1, 1)
        }
    });

    /// Host nanoseconds of a `mach_absolute_time` tick count, such as an
    /// `AudioTimeStamp::mHostTime` or an IOHID event time.
    #[inline(always)]
    #[must_use]
    pub fn mach_ticks_to_nanos(ticks: u64) -> u64 {
        let (numer, denom) = *TIMEBASE;
        if numer == denom {
            return ticks;
        }
        match ticks.checked_mul(u64::from(numer)) {
            Some(product) => product / u64::from(denom),
            None => {
                let nanos = u128::from(ticks) * u128::from(numer) / u128::from(denom);
                u64::try_from(nanos).unwrap_or(u64::MAX)
            }
        }
    }

    #[inline(always)]
    pub(super) fn now_nanos() -> u64 {
        // SAFETY: reads the host clock.
        mach_ticks_to_nanos(unsafe { mach_absolute_time() })
    }
}

#[cfg(all(unix, not(target_os = "macos")))]
mod platform {
    use std::ffi::{c_int, c_long};

    /// The host clock's `clockid_t`, `CLOCK_MONOTONIC`, for interfaces that
    /// name the clock their times are in.
    #[cfg(target_os = "linux")]
    pub const CLOCK_ID: c_int = 1;
    /// The host clock's `clockid_t`, `CLOCK_MONOTONIC`, for interfaces that
    /// name the clock their times are in.
    #[cfg(not(target_os = "linux"))]
    pub const CLOCK_ID: c_int = 4;

    /// `struct timespec`; both fields are a C `long` on these targets.
    #[repr(C)]
    pub(super) struct Timespec {
        pub(super) tv_sec: c_long,
        pub(super) tv_nsec: c_long,
    }

    unsafe extern "C" {
        pub(super) fn clock_gettime(clock: c_int, time: *mut Timespec) -> c_int;
    }

    #[inline(always)]
    pub(super) fn now_nanos() -> u64 {
        let mut time = Timespec {
            tv_sec: 0,
            tv_nsec: 0,
        };
        // SAFETY: `clock_gettime` writes one `timespec` into `time`; the
        // monotonic clock always exists.
        unsafe { clock_gettime(CLOCK_ID, &mut time) };
        super::timespec_nanos(time.tv_sec, time.tv_nsec).unwrap_or(0)
    }
}

#[cfg(test)]
mod tests {
    use super::{now_nanos, timespec_nanos, timeval_nanos};
    use std::time::{Duration, Instant};

    #[test]
    fn host_clock_advances_like_instant() {
        let host_before = now_nanos();
        let instant_before = Instant::now();
        std::thread::sleep(Duration::from_millis(20));
        let instant_elapsed = instant_before.elapsed().as_nanos() as i128;
        let host_elapsed = i128::from(now_nanos()) - i128::from(host_before);
        assert!(host_before > 0, "the raw clock starts at boot, not at zero");
        // Both read the same OS clock; scheduling between the reads differs.
        assert!(
            (host_elapsed - instant_elapsed).abs() < 2_000_000,
            "{host_elapsed} ns against {instant_elapsed} ns"
        );
    }

    #[test]
    fn kernel_times_convert_exactly() {
        assert_eq!(timespec_nanos(2, 3), Some(2_000_000_003));
        assert_eq!(timeval_nanos(2, 3), Some(2_000_003_000));
        assert_eq!(timespec_nanos(-1, 0), None);
        assert_eq!(timespec_nanos(0, -1), None);
        assert_eq!(timespec_nanos(i64::MAX, 0), None);
        assert_eq!(timeval_nanos(0, i64::MAX), None);
    }

    /// The host clock must be the clock kernels stamp events with:
    /// `CLOCK_MONOTONIC` is 1 on Linux and 4 on FreeBSD.
    #[cfg(all(unix, not(target_os = "macos")))]
    #[test]
    fn host_clock_is_clock_monotonic() {
        use super::platform::{Timespec, clock_gettime};
        let before = now_nanos();
        let mut time = Timespec {
            tv_sec: 0,
            tv_nsec: 0,
        };
        let clock = if cfg!(target_os = "linux") { 1 } else { 4 };
        // SAFETY: `clock_gettime` writes one `timespec` into `time`.
        assert_eq!(unsafe { clock_gettime(clock, &mut time) }, 0);
        let monotonic = timespec_nanos(time.tv_sec, time.tv_nsec).unwrap();
        let after = now_nanos();
        assert!(before <= monotonic && monotonic <= after, "{before} {monotonic} {after}");
    }

    #[cfg(windows)]
    #[test]
    fn qpc_conversion_matches_wide_arithmetic() {
        let hz = (*super::platform::FREQUENCY_HZ).expect("QPC frequency");
        for ticks in [0, 1, hz - 1, hz, hz + 1, u64::MAX / 1_000_000_000] {
            let expected = u64::try_from(u128::from(ticks) * 1_000_000_000 / u128::from(hz)).ok();
            assert_eq!(super::qpc_ticks_to_nanos(ticks), expected);
        }
        assert!(super::current_qpc_nanos().is_some());
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn mach_ticks_scale_by_the_timebase() {
        let (numer, denom) = *super::platform::TIMEBASE;
        let ticks = 3_000_000_123;
        assert_eq!(
            super::mach_ticks_to_nanos(ticks),
            (u128::from(ticks) * u128::from(numer) / u128::from(denom)) as u64
        );
    }
}
