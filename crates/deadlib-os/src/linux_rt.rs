//! Best-effort Linux thread timing and scheduling policy for main, audio, and
//! input threads. Uses raw libc FFI with zero external dependencies, never
//! requires root privileges, and restores prior thread state on drop.

use std::ffi::{c_int, c_ulong};
use std::io;

const PR_SET_TIMERSLACK: c_int = 29;
const PR_GET_TIMERSLACK: c_int = 30;
const MIN_TIMERSLACK_NS: c_ulong = 1;

const SCHED_OTHER: c_int = 0;
const SCHED_RR: c_int = 2;
const SCHED_RESET_ON_FORK: c_int = 0x4000_0000;

const RLIMIT_NICE: c_int = 13;
const RLIMIT_RTPRIO: c_int = 14;
const PRIO_PROCESS: c_int = 0;

/// Modest `SCHED_RR` ceiling for `AudioRender`: stays above normal desktop
/// threads while staying well below typical PipeWire/IRQ real-time threads.
const AUDIO_RENDER_TARGET_RT_PRIO: c_int = 20;

#[repr(C)]
#[derive(Clone, Copy)]
struct RLimit {
    rlim_cur: c_ulong,
    rlim_max: c_ulong,
}

#[repr(C)]
#[derive(Clone, Copy, Debug)]
struct SchedParam {
    sched_priority: c_int,
}

unsafe extern "C" {
    fn prctl(option: c_int, ...) -> c_int;
    fn getrlimit(resource: c_int, rlim: *mut RLimit) -> c_int;
    fn getpriority(which: c_int, who: u32) -> c_int;
    fn setpriority(which: c_int, who: u32, prio: c_int) -> c_int;
    fn sched_getscheduler(pid: c_int) -> c_int;
    fn sched_getparam(pid: c_int, param: *mut SchedParam) -> c_int;
    fn sched_setscheduler(pid: c_int, policy: c_int, param: *const SchedParam) -> c_int;
    fn __errno_location() -> *mut c_int;
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ThreadRole {
    Main,
    AudioRender,
    AudioDecode,
    Input,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct RoleProfile {
    label: &'static str,
    target_rt_prio: Option<c_int>,
    target_nice: c_int,
}

impl ThreadRole {
    #[inline(always)]
    const fn profile(self) -> RoleProfile {
        match self {
            // Keep Main strictly non-RT so uncapped render loops never starve
            // the compositor or kernel/audio real-time threads.
            Self::Main => RoleProfile {
                label: "main",
                target_rt_prio: None,
                target_nice: -5,
            },
            Self::AudioRender => RoleProfile {
                label: "audio_render",
                target_rt_prio: Some(AUDIO_RENDER_TARGET_RT_PRIO),
                target_nice: -10,
            },
            Self::AudioDecode => RoleProfile {
                label: "audio_decode",
                target_rt_prio: None,
                target_nice: -2,
            },
            Self::Input => RoleProfile {
                label: "input",
                target_rt_prio: None,
                target_nice: -10,
            },
        }
    }

    #[inline(always)]
    pub const fn label(self) -> &'static str {
        self.profile().label
    }
}

/// Summary of the Linux timing/scheduling changes that succeeded on a thread.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct AppliedPolicy {
    pub timer_slack_ns: Option<u64>,
    pub rt_priority: Option<i32>,
    pub nice: Option<i32>,
}

/// Restores a thread's previous timer slack and scheduling state on drop.
#[derive(Debug)]
pub struct ThreadPolicyGuard {
    applied: AppliedPolicy,
    previous_slack_ns: Option<c_ulong>,
    previous_sched: Option<(c_int, SchedParam)>,
    previous_nice: Option<c_int>,
}

impl ThreadPolicyGuard {
    #[inline(always)]
    #[must_use]
    pub const fn applied(&self) -> AppliedPolicy {
        self.applied
    }
}

impl Drop for ThreadPolicyGuard {
    fn drop(&mut self) {
        if let Some((policy, param)) = self.previous_sched.take() {
            // SAFETY: restores the calling thread's previously queried policy
            // and parameters; errors on shutdown are ignored.
            unsafe {
                let _ = sched_setscheduler(0, policy, &param);
            }
        }
        if let Some(nice) = self.previous_nice.take() {
            // SAFETY: restores the calling thread's previously queried nice.
            unsafe {
                let _ = setpriority(PRIO_PROCESS, 0, nice);
            }
        }
        if let Some(slack) = self.previous_slack_ns.take() {
            // SAFETY: restores the calling thread's previously queried timer
            // slack. Passing all 4 trailing arguments avoids reading uninit
            // registers under variadic C ABIs.
            unsafe {
                let _ = prctl(
                    PR_SET_TIMERSLACK,
                    slack,
                    0 as c_ulong,
                    0 as c_ulong,
                    0 as c_ulong,
                );
            }
        }
    }
}

/// Computes the best allowed `SCHED_RR` priority given `RLIMIT_RTPRIO`.
#[inline(always)]
const fn clamped_rt_priority(target: c_int, rlim_cur: c_ulong) -> Option<c_int> {
    if target <= 0 || rlim_cur == 0 {
        return None;
    }
    let limit = if rlim_cur > 99 { 99 } else { rlim_cur as c_int };
    let prio = if target < limit { target } else { limit };
    if prio > 0 { Some(prio) } else { None }
}

/// Computes the best allowed nice value given `RLIMIT_NICE` (`20 - nice`),
/// returning `None` if no improvement over `current_nice` is permitted.
#[inline(always)]
const fn clamped_nice_target(
    target_nice: c_int,
    current_nice: c_int,
    rlim_cur: c_ulong,
) -> Option<c_int> {
    let target = if target_nice < -20 {
        -20
    } else if target_nice > 19 {
        19
    } else {
        target_nice
    };
    if target >= current_nice {
        return None;
    }
    if rlim_cur <= 20 {
        return None;
    }
    let capped = if rlim_cur > 40 { 40 } else { rlim_cur as c_int };
    let floor = 20 - capped;
    let chosen = if target > floor { target } else { floor };
    if chosen < current_nice {
        Some(chosen)
    } else {
        None
    }
}

fn current_timerslack_ns() -> Option<c_ulong> {
    // SAFETY: `PR_GET_TIMERSLACK` takes no pointer arguments; passing 4 zero
    // trailing args satisfies the variadic C ABI. Real-time threads report 0.
    let res = unsafe {
        prctl(
            PR_GET_TIMERSLACK,
            0 as c_ulong,
            0 as c_ulong,
            0 as c_ulong,
            0 as c_ulong,
        )
    };
    if res < 0 { None } else { Some(res as c_ulong) }
}

fn current_nice_value() -> Option<c_int> {
    // SAFETY: `getpriority` can legitimately return `-1`, so clearing errno
    // before the call is required by POSIX to distinguish errors from nice -1.
    unsafe {
        *__errno_location() = 0;
        let value = getpriority(PRIO_PROCESS, 0);
        if value == -1 && io::Error::last_os_error().raw_os_error().unwrap_or(0) != 0 {
            None
        } else {
            Some(value)
        }
    }
}

fn query_rlimit(resource: c_int) -> Option<RLimit> {
    let mut lim = RLimit {
        rlim_cur: 0,
        rlim_max: 0,
    };
    // SAFETY: `lim` is a live mutable `RLimit` owned by this stack frame.
    if unsafe { getrlimit(resource, &mut lim) } == 0 {
        Some(lim)
    } else {
        None
    }
}

/// Applies best-effort Linux low-latency timer slack (`1 ns`) and scheduling
/// priority for the calling thread's `role`. Never fails; any privileged step
/// that is disallowed by current rlimits or kernel policy is skipped cleanly.
#[must_use]
pub fn boost_current_thread(role: ThreadRole) -> ThreadPolicyGuard {
    let profile = role.profile();
    let mut guard = ThreadPolicyGuard {
        applied: AppliedPolicy::default(),
        previous_slack_ns: None,
        previous_sched: None,
        previous_nice: None,
    };

    // 1. Reduce thread timer slack from the 50 us Linux default to 1 ns so
    //    `ppoll`, `WaitUntil`, and audio/input waits do not coalesce coarsely.
    let prev_slack = current_timerslack_ns();
    if prev_slack.is_none_or(|slack| slack > MIN_TIMERSLACK_NS) {
        // SAFETY: `PR_SET_TIMERSLACK` accepts a single `unsigned long` slack
        // in nanoseconds; all 4 trailing variadic args are provided.
        let ok = unsafe {
            prctl(
                PR_SET_TIMERSLACK,
                MIN_TIMERSLACK_NS,
                0 as c_ulong,
                0 as c_ulong,
                0 as c_ulong,
            )
        } == 0;
        if ok {
            guard.previous_slack_ns = prev_slack.or(Some(0));
            guard.applied.timer_slack_ns = Some(MIN_TIMERSLACK_NS as u64);
        }
    } else if let Some(slack) = prev_slack {
        guard.applied.timer_slack_ns = Some(slack as u64);
    }

    // 2. Apply best-effort `SCHED_RR | SCHED_RESET_ON_FORK` when requested for
    //    this role and permitted by `RLIMIT_RTPRIO`.
    if let Some(target_rt) = profile.target_rt_prio
        && let Some(lim) = query_rlimit(RLIMIT_RTPRIO)
        && let Some(prio) = clamped_rt_priority(target_rt, lim.rlim_cur)
    {
        // SAFETY: `pid == 0` queries/updates only the calling thread on Linux.
        let prev_policy = unsafe { sched_getscheduler(0) };
        let mut prev_param = SchedParam { sched_priority: 0 };
        let have_prev =
            prev_policy >= 0 && unsafe { sched_getparam(0, &mut prev_param) } == 0;
        let base_policy = prev_policy & !SCHED_RESET_ON_FORK;
        if have_prev && base_policy == SCHED_OTHER {
            let next_param = SchedParam {
                sched_priority: prio,
            };
            // SAFETY: valid `SCHED_RR | SCHED_RESET_ON_FORK` policy and live
            // `SchedParam` within `RLIMIT_RTPRIO`.
            if unsafe { sched_setscheduler(0, SCHED_RR | SCHED_RESET_ON_FORK, &next_param) } == 0 {
                // `SCHED_RESET_ON_FORK` is sticky for unprivileged threads:
                // restoring `SCHED_OTHER` must keep the flag set or Linux
                // returns `EPERM`.
                guard.previous_sched = Some((prev_policy | SCHED_RESET_ON_FORK, prev_param));
                guard.applied.rt_priority = Some(prio);
                if let Some(slack) = current_timerslack_ns() {
                    guard.applied.timer_slack_ns = Some(slack as u64);
                }
                return guard;
            }
        }
    }

    // 3. Apply best-effort negative nice value within `RLIMIT_NICE` for
    //    non-RT roles or when RT scheduling is unavailable.
    if let Some(current_nice) = current_nice_value()
        && let Some(lim) = query_rlimit(RLIMIT_NICE)
        && let Some(next_nice) = clamped_nice_target(profile.target_nice, current_nice, lim.rlim_cur)
    {
        // SAFETY: `PRIO_PROCESS, 0` adjusts only the calling thread on Linux.
        if unsafe { setpriority(PRIO_PROCESS, 0, next_nice) } == 0 {
            guard.previous_nice = Some(current_nice);
            guard.applied.nice = Some(next_nice);
        }
    }

    guard
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::thread;

    #[test]
    fn rt_priority_clamps_to_rlimit_and_rejects_zero() {
        assert_eq!(clamped_rt_priority(20, 0), None);
        assert_eq!(clamped_rt_priority(0, 99), None);
        assert_eq!(clamped_rt_priority(20, 10), Some(10));
        assert_eq!(clamped_rt_priority(20, 99), Some(20));
        assert_eq!(clamped_rt_priority(120, 200), Some(99));
    }

    #[test]
    fn nice_target_clamps_to_rlimit_and_never_worsens_current_nice() {
        assert_eq!(clamped_nice_target(-10, 0, 0), None);
        assert_eq!(clamped_nice_target(-10, 0, 20), None);
        assert_eq!(clamped_nice_target(-10, 0, 25), Some(-5));
        assert_eq!(clamped_nice_target(-10, 0, 31), Some(-10));
        assert_eq!(clamped_nice_target(-10, -10, 40), None);
        assert_eq!(clamped_nice_target(-5, -8, 40), None);
        assert_eq!(clamped_nice_target(-25, 0, 50), Some(-20));
    }

    #[test]
    fn boost_lowers_timerslack_and_restores_thread_state_on_drop() {
        // Run on a dedicated thread so process/test runner threads are unaffected.
        thread::spawn(|| {
            let before_slack = current_timerslack_ns();
            let before_nice = current_nice_value();
            let before_policy = unsafe { sched_getscheduler(0) };

            {
                let guard = boost_current_thread(ThreadRole::Main);
                assert_eq!(guard.applied().timer_slack_ns, Some(1));
                assert_eq!(current_timerslack_ns(), Some(1));
                // Main must never switch to RT scheduling.
                assert_eq!(guard.applied().rt_priority, None);
            }

            assert_eq!(current_timerslack_ns(), before_slack);
            assert_eq!(current_nice_value(), before_nice);
            assert_eq!(
                unsafe { sched_getscheduler(0) } & !SCHED_RESET_ON_FORK,
                before_policy & !SCHED_RESET_ON_FORK
            );
        })
        .join()
        .expect("main role thread test panicked");
    }

    #[test]
    fn audio_render_boost_restores_scheduling_on_drop() {
        thread::spawn(|| {
            let before_slack = current_timerslack_ns();
            let before_nice = current_nice_value();
            let before_policy = unsafe { sched_getscheduler(0) };

            {
                let guard = boost_current_thread(ThreadRole::AudioRender);
                let live_slack = current_timerslack_ns();
                assert!(
                    live_slack.is_some_and(|s| s <= 1),
                    "expected <= 1 ns timer slack, got {live_slack:?}"
                );
                assert_eq!(
                    guard.applied().timer_slack_ns,
                    live_slack.map(|s| s as u64)
                );
            }

            assert_eq!(current_timerslack_ns(), before_slack);
            assert_eq!(current_nice_value(), before_nice);
            assert_eq!(
                unsafe { sched_getscheduler(0) } & !SCHED_RESET_ON_FORK,
                before_policy & !SCHED_RESET_ON_FORK
            );
        })
        .join()
        .expect("audio render role thread test panicked");
    }
}
