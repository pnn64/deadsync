//! Optional display refresh and presentation timing for desktop backends.
//! On Wayland, timing comes asynchronously from `wp_presentation` on the
//! window event loop with no background polling thread.
use super::{Window, WindowId};

/// Presentation was synchronized to the vertical retrace (`WP_PRESENTATION_FEEDBACK_KIND_VSYNC`).
pub const PRESENTATION_FLAG_VSYNC: u32 = 0x1;
/// Display hardware provided the presentation timestamp (`WP_PRESENTATION_FEEDBACK_KIND_HW_CLOCK`).
pub const PRESENTATION_FLAG_HW_CLOCK: u32 = 0x2;
/// Display hardware signalled presentation completion (`WP_PRESENTATION_FEEDBACK_KIND_HW_COMPLETION`).
pub const PRESENTATION_FLAG_HW_COMPLETION: u32 = 0x4;
/// Buffer was scanned out directly without compositor copy (`WP_PRESENTATION_FEEDBACK_KIND_ZERO_COPY`).
pub const PRESENTATION_FLAG_ZERO_COPY: u32 = 0x8;
/// Output is operating at a fixed refresh rate (`WP_PRESENTATION_FEEDBACK_KIND_FIXED_RATE`).
pub const PRESENTATION_FLAG_FIXED_RATE: u32 = 0x10;
/// Output is operating at a variable refresh rate (`WP_PRESENTATION_FEEDBACK_KIND_VARIABLE_RATE`).
pub const PRESENTATION_FLAG_VARIABLE_RATE: u32 = 0x20;

const DEFAULT_SAMPLE_INTERVAL_NS: u64 = 16_000_000;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RefreshSample {
    pub sampled_ns: u64,
    pub vblank_ns: u64,
    pub period_ns: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PresentationFeedback {
    /// Host monotonic timestamp (`CLOCK_MONOTONIC`) when this event was received.
    pub sampled_ns: u64,
    /// Host monotonic timestamp (`CLOCK_MONOTONIC`) when the update first scanned out.
    pub presented_ns: u64,
    /// Compositor-predicted nanoseconds until the next refresh, or 0 if unknown.
    pub period_ns: u64,
    /// Host monotonic timestamp when presentation feedback was armed prior to commit.
    pub armed_ns: u64,
    /// Output vertical retrace counter (MSC), or 0 if unavailable.
    pub seq: u64,
    /// `wp_presentation_feedback::kind` bitmask.
    pub flags: u32,
    /// Output ID reported by `wp_presentation_feedback.sync_output`, or 0 if omitted.
    pub output_id: u32,
}

impl PresentationFeedback {
    #[inline]
    pub const fn is_vsync(self) -> bool {
        self.flags & PRESENTATION_FLAG_VSYNC != 0
    }

    #[inline]
    pub const fn is_hw_clock(self) -> bool {
        self.flags & PRESENTATION_FLAG_HW_CLOCK != 0
    }

    #[inline]
    pub const fn is_hw_completion(self) -> bool {
        self.flags & PRESENTATION_FLAG_HW_COMPLETION != 0
    }

    #[inline]
    pub const fn is_zero_copy(self) -> bool {
        self.flags & PRESENTATION_FLAG_ZERO_COPY != 0
    }

    #[inline]
    pub const fn is_fixed_rate(self) -> bool {
        self.flags & PRESENTATION_FLAG_FIXED_RATE != 0
    }

    #[inline]
    pub const fn is_variable_rate(self) -> bool {
        self.flags & PRESENTATION_FLAG_VARIABLE_RATE != 0
    }

    /// Measured monotonic duration from arming feedback before commit to first scanout.
    #[inline]
    pub const fn latency_ns(self) -> Option<u64> {
        if self.armed_ns == 0 {
            return None;
        }
        self.presented_ns.checked_sub(self.armed_ns)
    }

    /// Converts fixed-rate presentation feedback into a periodic `RefreshSample`.
    #[inline]
    pub const fn refresh_sample(self) -> Option<RefreshSample> {
        if self.sampled_ns == 0
            || self.presented_ns == 0
            || self.period_ns == 0
            || self.is_variable_rate()
        {
            return None;
        }
        Some(RefreshSample {
            sampled_ns: self.sampled_ns,
            vblank_ns: self.presented_ns,
            period_ns: self.period_ns,
        })
    }
}

#[inline]
pub(super) const fn should_arm_feedback(
    last: Option<PresentationFeedback>,
    now_ns: u64,
    interval_ns: u64,
) -> bool {
    let Some(feedback) = last else {
        return true;
    };
    now_ns.saturating_sub(feedback.sampled_ns) >= interval_ns
}

/// Non-blocking display refresh sampler backed by Wayland `wp_presentation`.
///
/// When the last received feedback is older than `interval_ns`, the sampler
/// arms presentation feedback on every subsequent call until a `presented`
/// event arrives. Bursting across a full refresh avoids phase-locking onto
/// discarded Mailbox submissions while staying quiet between intervals.
pub struct RefreshSampler {
    window_id: WindowId,
    supported: bool,
    interval_ns: u64,
    last: Option<PresentationFeedback>,
}

impl RefreshSampler {
    pub fn new(window: &Window) -> Self {
        Self::with_interval_ns(window, DEFAULT_SAMPLE_INTERVAL_NS)
    }

    pub fn with_interval_ns(window: &Window, interval_ns: u64) -> Self {
        Self {
            window_id: window.id(),
            supported: window.supports_presentation_feedback(),
            interval_ns,
            last: None,
        }
    }

    pub fn latest_feedback(&mut self, window: &Window) -> Option<PresentationFeedback> {
        if self.window_id != window.id() {
            self.window_id = window.id();
            self.supported = window.supports_presentation_feedback();
            self.last = None;
        }
        if !self.supported {
            return None;
        }
        self.last = window.latest_presentation_feedback();
        let now_ns = deadlib_platform::host_time::now_nanos();
        if should_arm_feedback(self.last, now_ns, self.interval_ns) {
            let _ = window.request_presentation_feedback();
        }
        self.last
    }

    pub fn latest(&mut self, window: &Window) -> Option<RefreshSample> {
        self.latest_feedback(window)
            .and_then(PresentationFeedback::refresh_sample)
    }
}
