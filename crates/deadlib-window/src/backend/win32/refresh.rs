//! Optional primary-display refresh timing. DWM queries can block, so keep
//! them and monitor lookups off the thread that drives game frames.
use super::{Window, monitor};
use crate::win32::{DWM_TIMING_INFO, DwmGetCompositionTimingInfo, HWND};
use deadlib_platform::host_time::{current_qpc_nanos, qpc_ticks_to_nanos};
use std::sync::{Arc, Mutex};
use std::time::Duration;

#[derive(Clone, Copy, Debug)]
pub struct RefreshSample {
    pub sampled_ns: u64,
    pub vblank_ns: u64,
    pub period_ns: u64,
}

fn sample(hwnd: HWND) -> Option<RefreshSample> {
    // The global DWM timing query does not identify a secondary display.
    if monitor::current(hwnd)? != monitor::primary()? {
        return None;
    }
    const _: () = assert!(size_of::<DWM_TIMING_INFO>() == 292);
    // SAFETY: All fields are integers. DWM writes the packed SDK structure
    // of the indicated size and requires a null window handle.
    let mut info: DWM_TIMING_INFO = unsafe { std::mem::zeroed() };
    info.cbSize = size_of::<DWM_TIMING_INFO>() as u32;
    let start = current_qpc_nanos()?;
    if unsafe { DwmGetCompositionTimingInfo(std::ptr::null_mut(), &mut info) } != 0 {
        return None;
    }
    let sampled_ns = current_qpc_nanos()?;
    let period_ns = qpc_ticks_to_nanos(info.qpcRefreshPeriod)?;
    if sampled_ns.checked_sub(start)? > period_ns {
        return None;
    }
    Some(RefreshSample {
        sampled_ns,
        vblank_ns: qpc_ticks_to_nanos(info.qpcVBlank)?,
        period_ns,
    })
}

pub struct RefreshSampler {
    hwnd: isize,
    shared: Arc<Mutex<Option<RefreshSample>>>,
    last: Option<RefreshSample>,
}

impl RefreshSampler {
    pub fn new(window: &Window) -> Self {
        let hwnd = window.raw() as isize;
        let shared = Arc::new(Mutex::new(None));
        let weak = Arc::downgrade(&shared);
        // No owning reference to the window or sampler on the worker.
        // On teardown the next poll exits without blocking the frame loop.
        if let Err(error) = std::thread::Builder::new()
            .name("display-refresh".into())
            .spawn(move || {
                let mut announced = false;
                while let Some(shared) = weak.upgrade() {
                    let reading = sample(hwnd as HWND);
                    if !announced && let Some(s) = reading {
                        deadlib_log::debug!(
                            "Primary display refresh timing available, period={} ns",
                            s.period_ns
                        );
                        announced = true;
                    }
                    let Ok(mut slot) = shared.lock() else { break };
                    *slot = reading;
                    drop(slot);
                    drop(shared);
                    std::thread::sleep(Duration::from_millis(30));
                }
            })
        {
            deadlib_log::warn!("Could not sample display refresh timing: {error}");
        }
        Self {
            hwnd,
            shared,
            last: None,
        }
    }

    pub fn latest(&mut self, window: &Window) -> Option<RefreshSample> {
        if self.hwnd != window.raw() as isize {
            *self = Self::new(window);
        }
        if let Ok(value) = self.shared.try_lock() {
            self.last = *value;
        }
        self.last
    }
}
