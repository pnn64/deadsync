//! Linux thread timing and scheduling wrapper over `deadlib_os::linux_rt`,
//! mirroring `windows_rt`'s role-based guards with structured diagnostics.

use deadlib_log::debug;
pub use deadlib_os::linux_rt::{AppliedPolicy, ThreadPolicyGuard, ThreadRole};

pub struct MainThreadTimingGuard {
    _thread_policy: ThreadPolicyGuard,
}

#[must_use]
pub fn boost_main_thread_timing() -> MainThreadTimingGuard {
    MainThreadTimingGuard {
        _thread_policy: boost_current_thread(ThreadRole::Main),
    }
}

#[must_use]
pub fn boost_current_thread(role: ThreadRole) -> ThreadPolicyGuard {
    let guard = deadlib_os::linux_rt::boost_current_thread(role);
    let applied = guard.applied();
    if applied != AppliedPolicy::default() {
        debug!(
            "Applied Linux thread policy for {}: timerslack_ns={:?} rt_prio={:?} nice={:?}",
            role.label(),
            applied.timer_slack_ns,
            applied.rt_priority,
            applied.nice
        );
    }
    guard
}
