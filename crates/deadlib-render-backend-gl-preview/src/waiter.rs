//! A reusable high-resolution waitable timer on Windows. The default Rust
//! thread::sleep currently opens/closes such a timer for every sleep; retain
//! one kernel object per pacing thread instead. No global timer resolution.
use crate::cadence::Cadence;
use std::time::{Duration, Instant};
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum WaitMode {
    #[default]
    Standard,
    Reusable,
    Spin,
}
pub struct FrameWaiter {
    mode: WaitMode,
    #[cfg(windows)]
    timer: Option<platform::Timer>,
    failures: u64,
}
impl FrameWaiter {
    pub fn new(requested: WaitMode) -> Self {
        #[cfg(windows)]
        let timer = if requested == WaitMode::Reusable {
            platform::Timer::new()
        } else {
            None
        };
        #[cfg(windows)]
        let supported = timer.is_some();
        #[cfg(not(windows))]
        let supported = false;
        let mode = if requested == WaitMode::Reusable && !supported {
            WaitMode::Standard
        } else {
            requested
        };
        Self {
            mode,
            #[cfg(windows)]
            timer,
            failures: 0,
        }
    }
    pub const fn mode(&self) -> WaitMode {
        self.mode
    }
    pub const fn failures(&self) -> u64 {
        self.failures
    }
    /// Sleep until the fine-spin margin, then return absolute wake lateness.
    /// A timer failure falls back using only the remaining time; never sleep
    /// for the original duration again after an interrupted timer operation.
    pub fn wait(&mut self, deadline: Instant, spin: Duration) -> Duration {
        if self.mode == WaitMode::Standard {
            return Cadence::wait(deadline, spin);
        }
        #[cfg(windows)]
        if let Some(timer) = &self.timer {
            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining > spin && !timer.sleep(remaining - spin) {
                self.failures += 1;
                self.timer = None;
                self.mode = WaitMode::Standard;
                return Cadence::wait(deadline, spin);
            }
        }
        while Instant::now() < deadline {
            core::hint::spin_loop();
        }
        Instant::now().saturating_duration_since(deadline)
    }
}
#[cfg(windows)]
mod platform {
    use std::{ffi::c_void, ptr, time::Duration};
    type Handle = *mut c_void;
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn CreateWaitableTimerExW(
            attributes: *const c_void,
            name: *const u16,
            flags: u32,
            access: u32,
        ) -> Handle;
        fn SetWaitableTimer(
            timer: Handle,
            due: *const i64,
            period: i32,
            completion: Option<unsafe extern "system" fn(*mut c_void, u32, u32)>,
            arg: *mut c_void,
            resume: i32,
        ) -> i32;
        fn WaitForSingleObject(timer: Handle, ms: u32) -> u32;
        fn CloseHandle(handle: Handle) -> i32;
    }
    pub(super) struct Timer(Handle);
    impl Timer {
        pub(super) fn new() -> Option<Self> {
            // HIGH_RESOLUTION, SYNCHRONIZE | TIMER_MODIFY_STATE.
            let h = unsafe { CreateWaitableTimerExW(ptr::null(), ptr::null(), 2, 0x0010_0002) };
            (!h.is_null()).then_some(Self(h))
        }
        pub(super) fn sleep(&self, duration: Duration) -> bool {
            let ticks = (duration.as_nanos() / 100).max(1).min(i64::MAX as u128) as i64;
            let due = -ticks;
            unsafe {
                SetWaitableTimer(self.0, &due, 0, None, ptr::null_mut(), 0) != 0
                    && WaitForSingleObject(self.0, u32::MAX) == 0
            }
        }
    }
    impl Drop for Timer {
        fn drop(&mut self) {
            if !self.0.is_null() {
                unsafe {
                    CloseHandle(self.0);
                }
            }
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn past_deadline_never_sleeps() {
        let d = Instant::now() - Duration::from_millis(2);
        for mode in [WaitMode::Standard, WaitMode::Reusable, WaitMode::Spin] {
            let mut w = FrameWaiter::new(mode);
            assert!(w.wait(d, Duration::ZERO) >= Duration::from_millis(2));
            assert_eq!(w.failures(), 0);
        }
    }
}
