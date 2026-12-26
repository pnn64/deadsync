//! Reference-compatible queue-completion telemetry. The old callback cell
//! is unnecessary here because one render thread owns the native queue.
use crate::vk;
use deadlib_render_core::{ClockDomainTrace, PresentModeTrace, PresentStats};
use std::collections::VecDeque;

#[cfg(target_os = "windows")]
#[inline(always)]
fn current_host_nanos() -> u64 {
    deadlib_platform::windows_rt::current_host_nanos()
}

#[cfg(not(target_os = "windows"))]
#[inline(always)]
const fn current_host_nanos() -> u64 {
    // Preserve the non-Windows completion contract: publish completed
    // present IDs without a calibrated host timestamp. GPU completion
    // is not a compositor/scanout timestamp.
    0
}

pub(super) struct Completions {
    pending: VecDeque<(u64, u32)>,
    next_id: u32,
    id: u32,
    last_reported: u32,
    host_ns: u64,
    interval_ns: u64,
    refresh_ns: u64,
}
impl Default for Completions {
    fn default() -> Self {
        Self {
            pending: VecDeque::with_capacity(4),
            next_id: 1,
            id: 0,
            last_reported: 0,
            host_ns: 0,
            interval_ns: 0,
            refresh_ns: 0,
        }
    }
}
impl Completions {
    pub(super) fn register(&mut self, submission: u64) -> u32 {
        let id = self.next_id;
        self.next_id = self.next_id.wrapping_add(1).max(1);
        self.pending.push_back((submission, id));
        id
    }
    pub(super) fn observe(&mut self, completed: u64) {
        self.observe_with(completed, current_host_nanos);
    }
    fn observe_with(&mut self, completed: u64, mut clock: impl FnMut() -> u64) {
        let mut retired = 0u32;
        let mut last_id = self.id;
        while self
            .pending
            .front()
            .is_some_and(|&(value, _)| value <= completed)
        {
            let (_, id) = self.pending.pop_front().unwrap();
            last_id = id;
            retired += 1;
        }
        if retired == 0 {
            return;
        }
        let host = clock();
        if retired == 1 {
            self.interval_ns = if host == 0 || self.host_ns == 0 {
                0
            } else {
                host.saturating_sub(self.host_ns)
            };
            if self.interval_ns != 0 {
                self.refresh_ns = if self.refresh_ns == 0 {
                    self.interval_ns
                } else {
                    self.refresh_ns
                        .saturating_mul(3)
                        .saturating_add(self.interval_ns)
                        / 4
                };
            }
        } else {
            // Multiple submissions completed between polls; do not emit a
            // synthetic burst interval or fold it into refresh_ns.
            self.interval_ns = 0;
        }
        if host != 0 {
            self.host_ns = host;
        }
        self.id = last_id;
    }
    pub(super) fn stats(
        &mut self,
        mode: vk::PresentModeKHR,
        submitted: u32,
        acquire_us: u32,
        wait_us: u32,
        pressure: bool,
        capture: bool,
        suboptimal: bool,
    ) -> PresentStats {
        let interval = if self.last_reported == self.id {
            0
        } else {
            self.last_reported = self.id;
            self.interval_ns
        };
        let in_flight_images = if self.id == 0 {
            1
        } else {
            submitted.saturating_sub(self.id).min(u8::MAX as u32) as u8
        };
        let refresh_paced = matches!(
            mode,
            vk::PresentModeKHR::FIFO | vk::PresentModeKHR::FIFO_RELAXED
        );
        PresentStats {
            mode: match mode {
                vk::PresentModeKHR::FIFO => PresentModeTrace::Fifo,
                vk::PresentModeKHR::FIFO_RELAXED => PresentModeTrace::FifoRelaxed,
                vk::PresentModeKHR::MAILBOX => PresentModeTrace::Mailbox,
                vk::PresentModeKHR::IMMEDIATE => PresentModeTrace::Immediate,
                _ => PresentModeTrace::Unknown,
            },
            display_clock: ClockDomainTrace::Unknown,
            host_clock: if cfg!(target_os = "windows") && self.host_ns != 0 {
                ClockDomainTrace::Qpc
            } else {
                ClockDomainTrace::Unknown
            },
            in_flight_images,
            waited_for_image: acquire_us >= 1000,
            applied_back_pressure: pressure && !capture && wait_us >= 1000,
            queue_idle_waited: capture && wait_us != 0,
            suboptimal,
            submitted_present_id: submitted,
            completed_present_id: self.id,
            // Only FIFO modes pace to the display refresh; uncapped Mailbox/Immediate
            // completion intervals reflect draw/cap cadence, not the monitor refresh period.
            refresh_ns: if refresh_paced { self.refresh_ns } else { 0 },
            actual_interval_ns: interval,
            host_present_ns: self.host_ns,
            ..Default::default()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[cfg(target_os = "linux")]
    #[test]
    fn linux_completion_ids_have_no_uncalibrated_host_timestamp() {
        let mut tracker = Completions::default();
        let first = tracker.register(1);
        tracker.observe(1);
        let second = tracker.register(2);
        tracker.observe(2);
        let stats = tracker.stats(vk::PresentModeKHR::FIFO, second, 0, 0, false, false, false);
        assert_eq!(first, 1);
        assert_eq!(stats.completed_present_id, second);
        assert_eq!(stats.host_clock, ClockDomainTrace::Unknown);
        assert_eq!(stats.host_present_ns, 0);
        assert_eq!(stats.actual_interval_ns, 0);
        assert_eq!(stats.refresh_ns, 0);
    }
    #[test]
    fn completion_ids_are_not_surface_submission_indices() {
        let mut tracker = Completions::default();
        assert_eq!(tracker.register(2), 1);
        assert_eq!(tracker.register(4), 2);
        tracker.observe_with(1, || panic!("early completion"));
        assert_eq!(tracker.id, 0);
        tracker.observe_with(3, || 100);
        let stats = tracker.stats(vk::PresentModeKHR::MAILBOX, 2, 999, 0, false, false, false);
        assert_eq!(stats.completed_present_id, 1);
        assert_eq!(stats.in_flight_images, 1);
        assert!(!stats.waited_for_image);
        tracker.observe_with(4, || 200);
        let stats = tracker.stats(vk::PresentModeKHR::FIFO, 2, 1000, 1000, true, false, false);
        assert_eq!(stats.actual_interval_ns, 100);
        assert_eq!(stats.refresh_ns, 100);
        assert!(stats.applied_back_pressure && stats.waited_for_image);
        assert_eq!(
            tracker
                .stats(vk::PresentModeKHR::FIFO, 2, 0, 0, false, false, false)
                .actual_interval_ns,
            0
        );
        tracker.register(9);
        tracker.observe_with(9, || 500);
        assert_eq!(tracker.refresh_ns, 150);
    }
    #[test]
    fn present_id_skips_zero_at_wrap() {
        let mut tracker = Completions::default();
        tracker.next_id = u32::MAX;
        assert_eq!(tracker.register(1), u32::MAX);
        assert_eq!(tracker.register(2), 1);
    }
    #[test]
    fn multi_completion_burst_and_uncapped_modes_do_not_corrupt_refresh() {
        let mut tracker = Completions::default();
        let a = tracker.register(1);
        let b = tracker.register(2);
        let c = tracker.register(3);
        tracker.observe_with(1, || 16_000_000);
        let mut calls = 0;
        tracker.observe_with(3, || {
            calls += 1;
            32_000_000
        });
        assert_eq!(calls, 1);
        let fifo = tracker.stats(vk::PresentModeKHR::FIFO, c, 0, 0, false, false, false);
        assert_eq!(fifo.completed_present_id, c);
        assert_eq!(fifo.actual_interval_ns, 0);
        assert_eq!(fifo.refresh_ns, 0);
        let d = tracker.register(4);
        tracker.observe_with(4, || 48_666_667);
        let fifo = tracker.stats(vk::PresentModeKHR::FIFO, d, 0, 0, false, false, false);
        assert_eq!(fifo.refresh_ns, 16_666_667);
        let imm = tracker.stats(vk::PresentModeKHR::IMMEDIATE, d, 0, 0, false, false, false);
        assert_eq!(imm.refresh_ns, 0);
        let mailbox = tracker.stats(vk::PresentModeKHR::MAILBOX, d, 0, 0, false, false, false);
        assert_eq!(mailbox.refresh_ns, 0);
        assert_eq!((a, b), (1, 2));
    }
}
