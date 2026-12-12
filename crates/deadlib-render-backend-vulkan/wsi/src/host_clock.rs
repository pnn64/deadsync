//! Same native monotonic clock units as DeadSync's audio/input snapshots,
//! independent of any game/session epoch. No dependency on the game crate.
use crate::vk::*;
use std::time::{Duration, Instant};

#[derive(Clone, Copy, Debug)]
pub struct HostClock {
    frequency: u64,
    domain: VkTimeDomainKHR,
}
fn scale_ticks(ticks: u64, frequency: u64) -> Option<u64> {
    if frequency == 0 {
        return None;
    }
    ((u128::from(ticks) * 1_000_000_000) / u128::from(frequency))
        .try_into()
        .ok()
}
impl HostClock {
    /// Native QPC (Windows) or CLOCK_MONOTONIC (64-bit Linux).
    /// Other systems keep the normal Instant-based cadence until their
    /// native clock ABI has been implemented and verified.
    pub fn new() -> Option<Self> {
        platform::clock()
    }
    pub fn now_ns(self) -> Option<u64> {
        self.convert(platform::raw()?)
    }
    pub fn resolution_ns(self) -> u64 {
        1_000_000_000u64.div_ceil(self.frequency).max(1)
    }
    pub(crate) fn domain(self) -> VkTimeDomainKHR {
        self.domain
    }
    pub(crate) fn convert(self, raw: u64) -> Option<u64> {
        if self.frequency == 1_000_000_000 {
            Some(raw)
        } else {
            scale_ticks(raw, self.frequency)
        }
    }
    /// Bracket the native reading to bridge to std::time::Instant without
    /// assuming that Instant's opaque epoch matches the native clock.
    pub fn instant_bridge(self) -> Option<HostInstantBridge> {
        let before = Instant::now();
        let host_ns = self.now_ns()?;
        let after = Instant::now();
        let span = after.checked_duration_since(before)?;
        let half = span / 2;
        Some(HostInstantBridge {
            host_ns,
            instant: before.checked_add(half)?,
            uncertainty_ns: duration_ns(span - half).saturating_add(self.resolution_ns()),
        })
    }
}
#[cfg(windows)]
mod platform {
    use super::*;
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn QueryPerformanceCounter(value: *mut i64) -> i32;
        fn QueryPerformanceFrequency(value: *mut i64) -> i32;
    }
    pub(super) fn clock() -> Option<HostClock> {
        let mut frequency = 0;
        if unsafe { QueryPerformanceFrequency(&mut frequency) } == 0 {
            return None;
        }
        Some(HostClock {
            frequency: u64::try_from(frequency).ok().filter(|v| *v != 0)?,
            domain: VK_TIME_DOMAIN_QUERY_PERFORMANCE_COUNTER_KHR,
        })
    }
    pub(super) fn raw() -> Option<u64> {
        let mut qpc = 0;
        if unsafe { QueryPerformanceCounter(&mut qpc) } == 0 {
            return None;
        }
        u64::try_from(qpc).ok()
    }
}
#[cfg(all(target_os = "linux", target_pointer_width = "64"))]
mod platform {
    use super::*;
    #[repr(C)]
    struct Timespec {
        seconds: i64,
        nanoseconds: i64,
    }
    unsafe extern "C" {
        fn clock_gettime(clock: i32, time: *mut Timespec) -> i32;
    }
    pub(super) fn clock() -> Option<HostClock> {
        Some(HostClock {
            frequency: 1_000_000_000,
            domain: VK_TIME_DOMAIN_CLOCK_MONOTONIC_KHR,
        })
    }
    pub(super) fn raw() -> Option<u64> {
        let mut time = Timespec {
            seconds: 0,
            nanoseconds: 0,
        };
        if unsafe { clock_gettime(1, &mut time) } != 0 {
            return None;
        }
        let s = u64::try_from(time.seconds).ok()?;
        let n = u64::try_from(time.nanoseconds).ok()?;
        if n >= 1_000_000_000 {
            return None;
        }
        s.checked_mul(1_000_000_000)?.checked_add(n)
    }
}
#[cfg(not(any(windows, all(target_os = "linux", target_pointer_width = "64"))))]
mod platform {
    use super::*;
    pub(super) fn clock() -> Option<HostClock> {
        None
    }
    pub(super) fn raw() -> Option<u64> {
        None
    }
}
#[derive(Clone, Copy, Debug)]
pub struct HostInstantBridge {
    pub host_ns: u64,
    pub instant: Instant,
    pub uncertainty_ns: u64,
}
impl HostInstantBridge {
    pub fn instant_at(self, host_ns: u64) -> Option<Instant> {
        if host_ns >= self.host_ns {
            self.instant
                .checked_add(Duration::from_nanos(host_ns - self.host_ns))
        } else {
            self.instant
                .checked_sub(Duration::from_nanos(self.host_ns - host_ns))
        }
    }
    pub fn host_at(self, instant: Instant) -> Option<u64> {
        if instant >= self.instant {
            self.host_ns
                .checked_add(duration_ns(instant - self.instant))
        } else {
            self.host_ns
                .checked_sub(duration_ns(self.instant - instant))
        }
    }
}
pub(crate) fn duration_ns(d: Duration) -> u64 {
    d.as_nanos().min(u128::from(u64::MAX)) as u64
}

/// A caller-supplied audio mapping: never changes playback clock or judgments.
/// The host timestamp uses HostClock's native nanosecond epoch, as do
/// MusicStreamClockSnapshot.valid_at_host_nanos and native input timestamps.
#[derive(Clone, Copy, Debug)]
pub struct AudioClockSample {
    pub valid_at_host_ns: u64,
    pub music_ns: i64,
    pub music_seconds_per_second: f64,
}
impl AudioClockSample {
    /// Project only the requested scene sample. Caller must obtain a fresh
    /// sample when playback rate, transport, or the audio mapping changes.
    pub fn music_at(self, host_ns: u64) -> Option<i64> {
        if !self.music_seconds_per_second.is_finite() {
            return None;
        }
        let delta = i128::from(host_ns) - i128::from(self.valid_at_host_ns);
        let advance = (delta as f64 * self.music_seconds_per_second).round();
        if !advance.is_finite() || advance < i64::MIN as f64 || advance >= -(i64::MIN as f64) {
            return None;
        }
        self.music_ns.checked_add(advance as i64)
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MusicTimeEstimate {
    pub music_ns: i64,
    pub uncertainty_ns: u64,
}
impl AudioClockSample {
    /// Bounded extrapolation from a fresh authoritative audio snapshot.
    /// Clock *mapping* uncertainty is scaled by playback speed; uncertainty
    /// of the supplied audio snapshot itself remains the caller's contract.
    pub fn project(
        self,
        estimate: crate::scanout::HostEstimate,
        max_extrapolation_ns: u64,
    ) -> Option<MusicTimeEstimate> {
        if self.valid_at_host_ns.abs_diff(estimate.host_ns) > max_extrapolation_ns {
            return None;
        }
        let uncertainty =
            (estimate.uncertainty_ns as f64 * self.music_seconds_per_second.abs()).ceil();
        if !uncertainty.is_finite() || uncertainty >= u64::MAX as f64 {
            return None;
        }
        Some(MusicTimeEstimate {
            music_ns: self.music_at(estimate.host_ns)?,
            uncertainty_ns: (uncertainty as u64).saturating_add(1),
        })
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn qpc_scaling_and_signed_projection() {
        assert_eq!(scale_ticks(10_000_005, 10_000_000), Some(1_000_000_500));
        assert_eq!(scale_ticks(u64::MAX, 1), None);
        let sample = AudioClockSample {
            valid_at_host_ns: 1_000_000_000,
            music_ns: -10_000_000,
            music_seconds_per_second: 1.5,
        };
        assert_eq!(sample.music_at(1_004_000_000), Some(-4_000_000));
        assert_eq!(sample.music_at(996_000_000), Some(-16_000_000));
        let estimate = crate::scanout::HostEstimate {
            host_ns: 1_004_000_000,
            uncertainty_ns: 1000,
        };
        assert_eq!(
            sample.project(estimate, 5_000_000),
            Some(MusicTimeEstimate {
                music_ns: -4_000_000,
                uncertainty_ns: 1501
            })
        );
        assert!(sample.project(estimate, 1_000_000).is_none());
    }
    #[test]
    fn instant_epoch_bridge_roundtrip() {
        let bridge = HostInstantBridge {
            host_ns: 5_000_000_000,
            instant: Instant::now(),
            uncertainty_ns: 20,
        };
        for t in [4_990_000_000, 5_000_000_000, 5_020_000_000] {
            assert_eq!(bridge.host_at(bridge.instant_at(t).unwrap()), Some(t));
        }
    }
}
