//! Optional Windows composition clock diagnostics. DWM is global, not a
//! per-window GL presentation clock; only use its reference on the primary
//! monitor and never infer actual application scanout from these values.
use crate::{Error, Result, cadence::Cadence, nanos};
use std::mem::offset_of;
use std::{
    ffi::c_void,
    ptr,
    time::{Duration, Instant},
};
#[repr(C, packed)]
struct Timing {
    size: u32,
    refresh_num: u32,
    refresh_den: u32,
    period: u64,
    compose_num: u32,
    compose_den: u32,
    vblank: u64,
    refresh: u64,
    // Remaining fields of the packed DWM_TIMING_INFO SDK contract.
    rest: [u8; 248],
}
const _: () = assert!(
    size_of::<Timing>() == 292
        && offset_of!(Timing, period) == 12
        && offset_of!(Timing, vblank) == 28
        && offset_of!(Timing, refresh) == 36
);
#[repr(C)]
struct MonitorInfo {
    size: u32,
    monitor: [i32; 4],
    work: [i32; 4],
    flags: u32,
}
#[link(name = "dwmapi")]
unsafe extern "system" {
    fn DwmGetCompositionTimingInfo(hwnd: *mut c_void, info: *mut Timing) -> i32;
}
#[link(name = "user32")]
unsafe extern "system" {
    fn MonitorFromWindow(hwnd: *mut c_void, flags: u32) -> *mut c_void;
    fn GetMonitorInfoW(monitor: *mut c_void, info: *mut MonitorInfo) -> i32;
}
#[link(name = "kernel32")]
unsafe extern "system" {
    fn QueryPerformanceCounter(value: *mut i64) -> i32;
    fn QueryPerformanceFrequency(value: *mut i64) -> i32;
}
#[derive(Clone, Copy, Debug)]
pub struct CompositionClock {
    /// DWM's refresh reference projected into the monotonic Instant domain.
    vblank: Instant,
    qpc_frequency: u64,
    qpc_period: u64,
    pub qpc_vblank: u64,
    pub refresh_count: u64,
    pub refresh_num: u32,
    pub refresh_den: u32,
    pub query_ns: u64,
    pub bridge_uncertainty_ns: u64,
}
fn ticks_duration(ticks: u64, frequency: u64) -> Option<Duration> {
    Some(Duration::from_nanos(
        u64::try_from(u128::from(ticks) * 1_000_000_000 / u128::from(frequency)).ok()?,
    ))
}
fn phase_error(target: Instant, anchor: Instant, period: u64) -> i64 {
    let offset = if target >= anchor {
        nanos(target.duration_since(anchor)) as i128
    } else {
        -i128::from(nanos(anchor.duration_since(target)))
    };
    let p = i128::from(period);
    let residue = offset.rem_euclid(p);
    let signed = if residue > p / 2 {
        residue - p
    } else {
        residue
    };
    -signed as i64
}
impl CompositionClock {
    /// Sample the global compositor clock for a primary-monitor window.
    /// This is a potentially blocking diagnostic, not a per-frame call.
    /// # Safety
    /// HWND must identify the live window being measured.
    pub unsafe fn sample(hwnd: *mut c_void) -> Result<Self> {
        if hwnd.is_null() {
            return Err(Error::Invalid("DWM timing requires a live window"));
        }
        let monitor = unsafe { MonitorFromWindow(hwnd, 2) };
        let mut m = MonitorInfo {
            size: size_of::<MonitorInfo>() as u32,
            monitor: [0; 4],
            work: [0; 4],
            flags: 0,
        };
        if monitor.is_null() || unsafe { GetMonitorInfoW(monitor, &mut m) } == 0 || m.flags & 1 == 0
        {
            return Err(Error::Unavailable(
                "DWM clock reference requires primary monitor",
            ));
        }
        let mut timing = Timing {
            size: size_of::<Timing>() as u32,
            refresh_num: 0,
            refresh_den: 0,
            period: 0,
            compose_num: 0,
            compose_den: 0,
            vblank: 0,
            refresh: 0,
            rest: [0; 248],
        };
        let start = Instant::now();
        let hr = unsafe { DwmGetCompositionTimingInfo(ptr::null_mut(), &mut timing) };
        let query_ns = nanos(start.elapsed());
        if hr < 0 {
            return Err(Error::Gl {
                operation: "DwmGetCompositionTimingInfo",
                code: hr as u32,
            });
        }
        let mut freq = 0i64;
        if unsafe { QueryPerformanceFrequency(&mut freq) } == 0 || freq <= 0 {
            return Err(Error::Unavailable("QPC frequency"));
        }
        let before = Instant::now();
        let mut now = 0i64;
        let status = unsafe { QueryPerformanceCounter(&mut now) };
        let after = Instant::now();
        let (frequency, period, stamp) = (freq as u64, timing.period, timing.vblank);
        if status == 0
            || now < 0
            || period == 0
            || timing.refresh_num == 0
            || timing.refresh_den == 0
            || stamp == 0
        {
            return Err(Error::Invalid("invalid DWM refresh sample"));
        }
        let nominal = f64::from(timing.refresh_num) / f64::from(timing.refresh_den);
        let measured = frequency as f64 / period as f64;
        if !(1.0..=1000.0).contains(&measured) || ((nominal - measured) / nominal).abs() > 0.02 {
            return Err(Error::Invalid("inconsistent DWM refresh rate"));
        }
        let qpc_now = now as u64;
        let delta = ticks_duration(qpc_now.abs_diff(stamp), frequency)
            .ok_or(Error::Invalid("DWM timestamp overflow"))?;
        if delta > Duration::from_millis(250) {
            return Err(Error::Invalid("stale DWM vblank reference"));
        }
        let span = after.duration_since(before);
        let middle = before + span / 2;
        let vblank = if qpc_now >= stamp {
            middle.checked_sub(delta)
        } else {
            middle.checked_add(delta)
        }
        .ok_or(Error::Invalid("DWM Instant bridge overflow"))?;
        Ok(Self {
            vblank,
            qpc_frequency: frequency,
            qpc_period: period,
            qpc_vblank: stamp,
            refresh_count: timing.refresh,
            refresh_num: timing.refresh_num,
            refresh_den: timing.refresh_den,
            query_ns,
            bridge_uncertainty_ns: nanos(span - span / 2) + (1_000_000_000u64.div_ceil(frequency)),
        })
    }
    pub const fn qpc_frequency(self) -> u64 {
        self.qpc_frequency
    }
    pub const fn qpc_period(self) -> u64 {
        self.qpc_period
    }
    pub const fn vblank(self) -> Instant {
        self.vblank
    }
    pub fn refresh_hz(self) -> f64 {
        self.qpc_frequency as f64 / self.qpc_period as f64
    }
    pub fn period(self) -> Duration {
        ticks_duration(self.qpc_period, self.qpc_frequency).unwrap()
    }
    /// Return the next rational cadence from the most recent requested phase;
    /// any earlier refreshes precede measurement and aren't counted missed.
    pub fn cadence(self, now: Instant, offset: Duration) -> Result<Cadence> {
        let period = nanos(self.period());
        let offset_ns = nanos(offset);
        if offset_ns >= period {
            return Err(Error::Invalid("phase must be inside one refresh period"));
        }
        let anchor = self
            .vblank
            .checked_add(offset)
            .ok_or(Error::Invalid("phase anchor overflow"))?;
        let epoch = if anchor <= now {
            let n = nanos(now - anchor) / period;
            anchor.checked_add(Duration::from_nanos(n * period))
        } else {
            let n = nanos(anchor - now).div_ceil(period);
            anchor.checked_sub(Duration::from_nanos(n * period))
        }
        .ok_or(Error::Invalid("phase epoch overflow"))?;
        Cadence::from_rate(epoch, self.qpc_frequency, self.qpc_period)
            .ok_or(Error::Invalid("DWM cadence rate"))
    }
    /// Signed correction to align a future scheduled tick to the nearest
    /// compositor phase. Never mutate audio or judgment time.
    pub fn correction_ns(self, target: Instant, offset: Duration) -> Result<i64> {
        if offset >= self.period() {
            return Err(Error::Invalid("phase outside refresh"));
        }
        let anchor = self
            .vblank
            .checked_add(offset)
            .ok_or(Error::Invalid("phase anchor"))?;
        Ok(phase_error(target, anchor, nanos(self.period())))
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn phase_correction_wraps_to_nearest_cycle() {
        let t = Instant::now();
        assert_eq!(
            phase_error(t + Duration::from_micros(4100), t, 4_166_667),
            66_667
        );
        assert_eq!(
            phase_error(t + Duration::from_micros(100), t, 4_166_667),
            -100_000
        );
        assert_eq!(
            phase_error(t - Duration::from_micros(100), t, 4_166_667),
            100_000
        );
    }
    #[test]
    fn aligned_cadence_does_not_count_old_refreshes() {
        let now = Instant::now();
        let c = CompositionClock {
            vblank: now - Duration::from_millis(17),
            qpc_frequency: 10_000_000,
            qpc_period: 41_667,
            qpc_vblank: 1,
            refresh_count: 1,
            refresh_num: 240,
            refresh_den: 1,
            query_ns: 0,
            bridge_uncertainty_ns: 1,
        };
        let mut cadence = c.cadence(now, Duration::from_micros(500)).unwrap();
        let t = cadence.next(now);
        assert_eq!(t.missed_ticks, 0);
        assert!(t.target > now && t.target - now <= c.period());
        assert!(
            c.correction_ns(t.target, Duration::from_micros(500))
                .unwrap()
                .abs()
                <= 1
        );
    }
}
