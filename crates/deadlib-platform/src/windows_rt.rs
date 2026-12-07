pub use deadlib_os::host_time::{
    current_qpc_nanos, now_nanos as current_host_nanos, qpc_ticks_to_nanos,
};
use deadlib_log::{debug, warn};
use std::{ffi::c_void, io};
use windows_sys::Win32::Foundation::HANDLE;
use windows_sys::Win32::Media::{timeBeginPeriod, timeEndPeriod};
use windows_sys::Win32::System::Threading::{
    self, AVRT_PRIORITY, AVRT_PRIORITY_CRITICAL, AVRT_PRIORITY_HIGH, AVRT_PRIORITY_NORMAL,
    GetCurrentThread, SetThreadPriority, THREAD_PRIORITY, THREAD_PRIORITY_ABOVE_NORMAL,
    THREAD_PRIORITY_HIGHEST,
};
use windows_sys::{core::PCWSTR, w};

#[derive(Clone, Copy)]
pub enum ThreadRole {
    Main,
    AudioRender,
    AudioDecode,
    Input,
}

struct ThreadProfile {
    label: &'static str,
    task_name: &'static str,
    mmcss_task: PCWSTR,
    mmcss_priority: AVRT_PRIORITY,
    fallback_priority: THREAD_PRIORITY,
    fallback_label: &'static str,
}

impl ThreadRole {
    const fn profile(self) -> ThreadProfile {
        match self {
            Self::Main => ThreadProfile {
                label: "main",
                task_name: "Games",
                mmcss_task: w!("Games"),
                mmcss_priority: AVRT_PRIORITY_HIGH,
                fallback_priority: THREAD_PRIORITY_HIGHEST,
                fallback_label: "THREAD_PRIORITY_HIGHEST",
            },
            Self::AudioRender => ThreadProfile {
                label: "audio_render",
                task_name: "Pro Audio",
                mmcss_task: w!("Pro Audio"),
                mmcss_priority: AVRT_PRIORITY_CRITICAL,
                fallback_priority: THREAD_PRIORITY_HIGHEST,
                fallback_label: "THREAD_PRIORITY_HIGHEST",
            },
            Self::AudioDecode => ThreadProfile {
                label: "audio_decode",
                task_name: "Audio",
                mmcss_task: w!("Audio"),
                mmcss_priority: AVRT_PRIORITY_NORMAL,
                fallback_priority: THREAD_PRIORITY_ABOVE_NORMAL,
                fallback_label: "THREAD_PRIORITY_ABOVE_NORMAL",
            },
            Self::Input => ThreadProfile {
                label: "input",
                task_name: "Games",
                mmcss_task: w!("Games"),
                mmcss_priority: AVRT_PRIORITY_HIGH,
                fallback_priority: THREAD_PRIORITY_HIGHEST,
                fallback_label: "THREAD_PRIORITY_HIGHEST",
            },
        }
    }
}

pub struct ThreadPolicyGuard {
    mmcss_handle: Option<HANDLE>,
}

pub struct MainThreadTimingGuard {
    timer_period_ms: u32,
    _thread_policy: ThreadPolicyGuard,
}

impl Drop for ThreadPolicyGuard {
    fn drop(&mut self) {
        let Some(handle) = self.mmcss_handle.take() else {
            return;
        };
        // SAFETY: `handle` only comes from a successful
        // `AvSetMmThreadCharacteristicsW` call in `boost_current_thread`, so it is
        // a live MMCSS handle owned by this guard and can be reverted exactly once.
        unsafe {
            if Threading::AvRevertMmThreadCharacteristics(handle) == 0 {
                let e = io::Error::last_os_error();
                warn!("Failed to leave MMCSS thread class: {e}");
            }
        }
    }
}

impl Drop for MainThreadTimingGuard {
    fn drop(&mut self) {
        // SAFETY: `timeEndPeriod` takes only the timer-resolution value. We pass
        // the same value requested by `boost_main_thread_timing` and ignore any
        // OS-level failure because this is best-effort shutdown cleanup.
        unsafe {
            let _ = timeEndPeriod(self.timer_period_ms);
        }
    }
}

impl ThreadPolicyGuard {
    #[inline(always)]
    #[must_use]
    pub fn into_mmcss_token(mut self) -> usize {
        self.mmcss_handle
            .take()
            .map(|handle| handle as usize)
            .unwrap_or(0)
    }
}

#[inline(always)]
pub fn restore_thread_policy_token(token: usize) {
    if token == 0 {
        return;
    }
    // SAFETY: `token` comes from a successful `AvSetMmThreadCharacteristicsW`
    // handle captured by `ThreadPolicyGuard::into_mmcss_token`, and this call
    // consumes that handle exactly once when the input crate's guard drops.
    unsafe {
        let handle = token as *mut c_void;
        if Threading::AvRevertMmThreadCharacteristics(handle) == 0 {
            let e = io::Error::last_os_error();
            warn!("Failed to leave MMCSS thread class: {e}");
        }
    }
}

#[inline(always)]
fn apply_fallback_priority(profile: ThreadProfile) {
    // SAFETY: `GetCurrentThread` returns the pseudo-handle for the current
    // thread, and `profile.fallback_priority` is one of the documented Win32
    // constants accepted by `SetThreadPriority`.
    unsafe {
        if SetThreadPriority(GetCurrentThread(), profile.fallback_priority) == 0 {
            let e = io::Error::last_os_error();
            warn!(
                "Failed to set Windows thread priority for {} to {}: {e}",
                profile.label, profile.fallback_label
            );
        } else {
            debug!(
                "Applied Windows fallback thread priority for {}: {}",
                profile.label, profile.fallback_label
            );
        }
    }
}

#[must_use]
pub fn boost_main_thread_timing() -> MainThreadTimingGuard {
    let timer_period_ms = 1u32;
    // SAFETY: `timeBeginPeriod` takes only the requested resolution and does not
    // retain pointers into Rust memory. We handle the return code explicitly.
    unsafe {
        let timer_result = timeBeginPeriod(timer_period_ms);
        if timer_result == 0 {
            debug!("Requested Windows timer resolution: {timer_period_ms}ms");
        } else {
            warn!(
                "Failed to request Windows timer resolution {timer_period_ms}ms: MMRESULT={timer_result}"
            );
        }
    }

    MainThreadTimingGuard {
        timer_period_ms,
        _thread_policy: boost_current_thread(ThreadRole::Main),
    }
}

#[must_use]
pub fn boost_current_thread(role: ThreadRole) -> ThreadPolicyGuard {
    let profile = role.profile();
    let mut task_index = 0u32;
    // SAFETY: `profile.mmcss_task` is a static wide string and `task_index`
    // points to a live local that Win32 fills before returning.
    let mmcss =
        unsafe { Threading::AvSetMmThreadCharacteristicsW(profile.mmcss_task, &mut task_index) };
    if !mmcss.is_null() {
        let handle = mmcss;
        // SAFETY: `handle` was returned by
        // `AvSetMmThreadCharacteristicsW` above and remains valid until this
        // thread leaves the MMCSS class or the guard drops.
        unsafe {
            if Threading::AvSetMmThreadPriority(handle, profile.mmcss_priority) == 0 {
                let e = io::Error::last_os_error();
                warn!(
                    "Failed to set MMCSS priority for {} (task '{}'): {e}",
                    profile.label, profile.task_name
                );
            } else {
                debug!(
                    "Applied MMCSS thread policy for {} (task='{}', task_index={})",
                    profile.label, profile.task_name, task_index
                );
            }
        }
        ThreadPolicyGuard {
            mmcss_handle: Some(handle),
        }
    } else {
        let e = io::Error::last_os_error();
        warn!(
            "Failed to enter MMCSS for {} (task '{}'): {e}. Falling back to {}.",
            profile.label, profile.task_name, profile.fallback_label
        );
        apply_fallback_priority(profile);
        ThreadPolicyGuard { mmcss_handle: None }
    }
}
