//! The host clock: the operating system's monotonic clock in integer
//! nanoseconds. It is `QueryPerformanceCounter` on Windows, `CLOCK_MONOTONIC`
//! on Linux and FreeBSD, and `mach_absolute_time` on macOS. Audio and input
//! devices that use these clocks convert by unit arithmetic alone. Other
//! device clock domains need an explicit conversion at their backend boundary.
//! Process-relative UI time is separate from this native timestamp domain.

/// The current host time in nanoseconds.
#[inline(always)]
#[must_use]
pub fn now_nanos() -> u64 {
    platform::now_nanos()
}

/// Host nanoseconds of a `timespec` in the host clock (`CLOCK_MONOTONIC`).
/// Accepts the native `time_t` and nanosecond field widths, which can differ
/// from C `long` on 32-bit targets.
#[inline(always)]
#[must_use]
pub fn timespec_nanos(seconds: impl Into<i64>, nanoseconds: impl Into<i64>) -> Option<u64> {
    let seconds = u64::try_from(seconds.into()).ok()?;
    let nanoseconds = u64::try_from(nanoseconds.into()).ok()?;
    if nanoseconds >= 1_000_000_000 {
        return None;
    }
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
    use std::sync::{
        LazyLock,
        atomic::{AtomicU64, Ordering},
    };

    const NANOS_PER_SECOND: u64 = 1_000_000_000;
    const QPC_SCALE_UNINIT: u64 = 0;
    const QPC_SCALE_GENERAL: u64 = u64::MAX;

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

    /// Cached exact integer multiplier (`1_000_000_000 / hz`) when QPC
    /// frequency evenly divides one billion (e.g. Windows' standard 10 MHz
    /// frequency gives `100`), `QPC_SCALE_GENERAL` otherwise, or
    /// `QPC_SCALE_UNINIT` before first query.
    static QPC_EXACT_MUL: AtomicU64 = AtomicU64::new(QPC_SCALE_UNINIT);

    #[inline(always)]
    pub(super) const fn exact_mul_for_hz(hz: u64) -> Option<u64> {
        if hz != 0 && NANOS_PER_SECOND % hz == 0 {
            Some(NANOS_PER_SECOND / hz)
        } else {
            None
        }
    }

    #[inline(always)]
    pub(super) fn qpc_ticks_to_nanos_for_hz(ticks: u64, hz: u64) -> Option<u64> {
        if let Some(mul) = exact_mul_for_hz(hz) {
            return ticks.checked_mul(mul);
        }
        ((u128::from(ticks) * u128::from(NANOS_PER_SECOND)) / u128::from(hz))
            .try_into()
            .ok()
    }

    #[cold]
    #[inline(never)]
    fn qpc_ticks_to_nanos_slow(ticks: u64, scale: u64) -> Option<u64> {
        let hz = (*FREQUENCY_HZ)?;
        if scale == QPC_SCALE_UNINIT {
            let next = exact_mul_for_hz(hz).unwrap_or(QPC_SCALE_GENERAL);
            QPC_EXACT_MUL.store(next, Ordering::Relaxed);
        }
        qpc_ticks_to_nanos_for_hz(ticks, hz)
    }

    /// Nanoseconds for a QPC tick count, or `None` when QPC is unavailable.
    #[inline(always)]
    #[must_use]
    pub fn qpc_ticks_to_nanos(ticks: u64) -> Option<u64> {
        let scale = QPC_EXACT_MUL.load(Ordering::Relaxed);
        if scale.wrapping_sub(1) < NANOS_PER_SECOND {
            return ticks.checked_mul(scale);
        }
        qpc_ticks_to_nanos_slow(ticks, scale)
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

    /// The kernel's tick-to-nanosecond ratio; do not assume ticks are nanoseconds.
    pub(super) static TIMEBASE: LazyLock<(u32, u32)> = LazyLock::new(|| {
        let mut info = TimebaseInfo { numer: 0, denom: 0 };
        // SAFETY: the call writes one `mach_timebase_info` into a live local.
        let ok = unsafe { mach_timebase_info(&mut info) } == 0;
        assert!(
            ok && info.numer != 0 && info.denom != 0,
            "mach_timebase_info returned an invalid host clock timebase"
        );
        (info.numer, info.denom)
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
    use std::ffi::c_int;

    /// The host clock's `clockid_t`, `CLOCK_MONOTONIC`, for interfaces that
    /// name the clock their times are in.
    #[cfg(target_os = "linux")]
    pub const CLOCK_ID: c_int = 1;
    /// The host clock's `clockid_t`, `CLOCK_MONOTONIC`, for interfaces that
    /// name the clock their times are in.
    #[cfg(not(target_os = "linux"))]
    pub const CLOCK_ID: c_int = 4;

    // FreeBSD's x86 headers retain 32-bit time_t on i386, while ARM uses
    // 64-bit time_t. Modern musl (1.2+) always uses 64-bit time_t. GNU x32 and
    // riscv32 also have native 64-bit time_t; other GNU32 targets retain time32
    // for the unsuffixed clock_gettime symbol used below.
    #[cfg(any(
        all(target_os = "freebsd", not(target_arch = "x86")),
        all(target_os = "linux", target_env = "musl"),
        all(
            target_os = "linux",
            target_env = "gnu",
            any(target_arch = "x86_64", target_arch = "riscv32")
        )
    ))]
    type TimeT = i64;
    #[cfg(not(any(
        all(target_os = "freebsd", not(target_arch = "x86")),
        all(target_os = "linux", target_env = "musl"),
        all(
            target_os = "linux",
            target_env = "gnu",
            any(target_arch = "x86_64", target_arch = "riscv32")
        )
    )))]
    type TimeT = std::ffi::c_long;

    // GNU x32 follows the 64-bit syscall word size for tv_nsec as well.
    #[cfg(all(target_os = "linux", target_env = "gnu", target_arch = "x86_64"))]
    type Nanoseconds = i64;
    #[cfg(not(all(target_os = "linux", target_env = "gnu", target_arch = "x86_64")))]
    type Nanoseconds = std::ffi::c_long;

    /// Native libc `struct timespec`. The explicit padding is required even on
    /// i386, where Rust's i64 has only 4-byte alignment. On big-endian time64
    /// targets it precedes the 32-bit nanosecond field.
    #[repr(C)]
    #[derive(Default)]
    pub(super) struct Timespec {
        pub(super) tv_sec: TimeT,
        #[cfg(all(
            target_os = "linux",
            target_pointer_width = "32",
            any(target_env = "musl", all(target_env = "gnu", target_arch = "riscv32")),
            target_endian = "big"
        ))]
        _padding: c_int,
        pub(super) tv_nsec: Nanoseconds,
        #[cfg(all(
            target_os = "linux",
            target_pointer_width = "32",
            any(target_env = "musl", all(target_env = "gnu", target_arch = "riscv32")),
            target_endian = "little"
        ))]
        _padding: c_int,
    }

    unsafe extern "C" {
        // Musl's existing 32-bit architectures keep clock_gettime as a time32
        // compatibility symbol. Its 1.2+ headers redirect native time64 callers
        // to __clock_gettime64. New time64-only architectures need no redirect.
        #[cfg_attr(
            all(
                target_os = "linux",
                target_env = "musl",
                target_pointer_width = "32",
                not(any(target_arch = "riscv32", target_arch = "hexagon"))
            ),
            link_name = "__clock_gettime64"
        )]
        pub(super) fn clock_gettime(clock: c_int, time: *mut Timespec) -> c_int;
    }

    #[inline(always)]
    pub(super) fn now_nanos() -> u64 {
        let mut time = Timespec::default();
        // SAFETY: `clock_gettime` writes one `timespec` into `time`; the
        // monotonic clock always exists.
        if unsafe { clock_gettime(CLOCK_ID, &mut time) } != 0 {
            return 0;
        }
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
        assert_eq!(timespec_nanos(0, 999_999_999), Some(999_999_999));
        assert_eq!(timespec_nanos(0, 1_000_000_000), None);
        assert_eq!(timeval_nanos(0, -1), None);
        assert_eq!(timeval_nanos(0, 999_999), Some(999_999_000));
        assert_eq!(timeval_nanos(0, 1_000_000), None);
        assert_eq!(timespec_nanos(i64::MAX, 0), None);
        assert_eq!(timeval_nanos(0, i64::MAX), None);
    }

    #[cfg(all(unix, not(target_os = "macos")))]
    #[test]
    fn timespec_layout_matches_native_libc() {
        use super::platform::Timespec;
        use std::mem::{offset_of, size_of, size_of_val};

        let mut time = Timespec::default();
        let time64 = size_of_val(&time.tv_sec) == 8;
        let padded_big_endian = cfg!(all(
            target_os = "linux",
            target_pointer_width = "32",
            any(
                target_env = "musl",
                all(target_env = "gnu", target_arch = "riscv32")
            ),
            target_endian = "big"
        ));
        assert_eq!(offset_of!(Timespec, tv_sec), 0);
        assert_eq!(
            offset_of!(Timespec, tv_nsec),
            if padded_big_endian {
                12
            } else if time64 {
                8
            } else {
                4
            }
        );
        assert_eq!(size_of::<Timespec>(), if time64 { 16 } else { 8 });
        if time64 {
            time.tv_sec = (1_i64 << 32).try_into().expect("64-bit time_t");
            time.tv_nsec = 123;
            assert_eq!(
                timespec_nanos(time.tv_sec, time.tv_nsec),
                Some(4_294_967_296_000_000_123)
            );
        }
    }

    /// The host clock must be the clock kernels stamp events with:
    /// `CLOCK_MONOTONIC` is 1 on Linux and 4 on FreeBSD.
    #[cfg(all(unix, not(target_os = "macos")))]
    #[test]
    fn host_clock_is_clock_monotonic() {
        use super::platform::{Timespec, clock_gettime};
        let before = now_nanos();
        let mut time = Timespec::default();
        let clock = if cfg!(target_os = "linux") { 1 } else { 4 };
        // SAFETY: `clock_gettime` writes one `timespec` into `time`.
        assert_eq!(unsafe { clock_gettime(clock, &mut time) }, 0);
        let monotonic = timespec_nanos(time.tv_sec, time.tv_nsec).unwrap();
        let after = now_nanos();
        assert!(
            before <= monotonic && monotonic <= after,
            "{before} {monotonic} {after}"
        );
    }

    #[cfg(windows)]
    #[test]
    fn qpc_conversion_matches_wide_arithmetic() {
        let hz = (*super::platform::FREQUENCY_HZ).expect("QPC frequency");
        for ticks in [
            0,
            1,
            hz - 1,
            hz,
            hz + 1,
            u64::MAX / 1_000_000_000,
            u64::MAX / 100,
            u64::MAX / 100 + 1,
            u64::MAX,
        ] {
            let expected = u64::try_from(u128::from(ticks) * 1_000_000_000 / u128::from(hz)).ok();
            assert_eq!(super::qpc_ticks_to_nanos(ticks), expected);
        }
        for test_hz in [
            1,
            1_000_000,
            3_579_545,
            10_000_000,
            14_318_180,
            25_000_000,
            1_000_000_000,
            2_400_000_000,
            u64::MAX,
        ] {
            for ticks in [
                0,
                1,
                test_hz.saturating_sub(1),
                test_hz,
                test_hz.saturating_add(1),
                u64::MAX / 1_000_000_000,
                u64::MAX / 100,
                u64::MAX / 100 + 1,
                u64::MAX,
            ] {
                let expected =
                    u64::try_from(u128::from(ticks) * 1_000_000_000 / u128::from(test_hz)).ok();
                assert_eq!(
                    super::platform::qpc_ticks_to_nanos_for_hz(ticks, test_hz),
                    expected,
                    "hz={test_hz} ticks={ticks}"
                );
            }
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
