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
const PHASE_LOCK_MIN_SAMPLES: u32 = 16;
const MIN_ARM_GAP_FLOOR_NS: u64 = 250_000;
const MIN_ARM_GAP_CEIL_NS: u64 = 1_000_000;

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

/// Phase-gated, starvation-safe feedback arming policy.
///
/// - During warmup (`observed_vblanks < 16`) or stale recovery (missed 2+
///   refreshes), arms across the cycle while spacing requests by at least
///   `clamp(period / 16, 250 us, 1 ms)` so high-FPS loops on 60 Hz outputs
///   cannot exhaust the 32-slot `wp_presentation_feedback` pool before the
///   pre-vblank latch window.
/// - Once phase-locked, arms only inside the predicted latch window around
///   `last.armed_ns (mod period_ns)` (widened to cover the observed frame gap
///   at lower frame rates), cutting Wayland proxy/IPC churn while capturing
///   every scanout with unbiased `presented_ns - armed_ns` latency.
#[inline]
pub(super) const fn should_arm_phase_gated(
    last: Option<PresentationFeedback>,
    observed_vblanks: u32,
    last_armed_ns: u64,
    frame_gap_ns: u64,
    now_ns: u64,
    interval_ns: u64,
) -> bool {
    if !should_arm_feedback(last, now_ns, interval_ns) {
        return false;
    }
    let Some(fb) = last else {
        return last_armed_ns == 0 || now_ns.saturating_sub(last_armed_ns) >= MIN_ARM_GAP_FLOOR_NS;
    };
    let period = fb.period_ns;
    let min_gap = if period == 0 {
        MIN_ARM_GAP_FLOOR_NS
    } else {
        let p16 = period / 16;
        if p16 < MIN_ARM_GAP_FLOOR_NS {
            MIN_ARM_GAP_FLOOR_NS
        } else if p16 > MIN_ARM_GAP_CEIL_NS {
            MIN_ARM_GAP_CEIL_NS
        } else {
            p16
        }
    };
    if last_armed_ns != 0 && now_ns.saturating_sub(last_armed_ns) < min_gap {
        return false;
    }
    if period == 0 || fb.armed_ns == 0 || observed_vblanks < PHASE_LOCK_MIN_SAMPLES {
        return true;
    }
    // If compositor timing shifted enough to miss two refreshes, immediately
    // fall back to full-cycle arming until a new presentation re-locks phase.
    let stale_limit = period.saturating_mul(2).saturating_add(period / 2);
    if now_ns.saturating_sub(fb.sampled_ns) >= stale_limit {
        return true;
    }
    let base_lead = period / 5;
    let base_lead = if base_lead < 700_000 {
        700_000
    } else if base_lead > 1_800_000 {
        1_800_000
    } else {
        base_lead
    };
    let gap = if frame_gap_ns < period {
        frame_gap_ns
    } else {
        period
    };
    let lead_margin = if gap > base_lead { gap } else { base_lead };
    let lag_base = period / 8;
    let lag_margin = if lag_base < 400_000 {
        400_000
    } else if lag_base > 1_000_000 {
        1_000_000
    } else {
        lag_base
    };
    if lead_margin.saturating_add(lag_margin) >= period {
        return true;
    }
    let phase = now_ns.saturating_sub(fb.armed_ns) % period;
    phase <= lag_margin || phase >= period - lead_margin
}

/// Non-blocking display refresh sampler backed by Wayland `wp_presentation`.
///
/// Caches the latest feedback behind a lock-free sequence check and arms
/// `wp_presentation_feedback` using phase-gated, starvation-safe pacing.
pub struct RefreshSampler {
    window_id: WindowId,
    supported: bool,
    interval_ns: u64,
    last_seq: u64,
    last: Option<PresentationFeedback>,
    observed_vblanks: u32,
    last_vblank_ns: u64,
    last_armed_ns: u64,
    last_call_ns: u64,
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
            last_seq: 0,
            last: None,
            observed_vblanks: 0,
            last_vblank_ns: 0,
            last_armed_ns: 0,
            last_call_ns: 0,
        }
    }

    pub fn latest_feedback(&mut self, window: &Window) -> Option<PresentationFeedback> {
        if self.window_id != window.id() {
            self.window_id = window.id();
            self.supported = window.supports_presentation_feedback();
            self.last_seq = 0;
            self.last = None;
            self.observed_vblanks = 0;
            self.last_vblank_ns = 0;
            self.last_armed_ns = 0;
            self.last_call_ns = 0;
        }
        if !self.supported {
            return None;
        }
        let seq = window.presentation_seq();
        if seq != self.last_seq {
            self.last_seq = seq;
            self.last = window.latest_presentation_feedback();
            match self.last {
                Some(fb) if fb.presented_ns != 0 && fb.presented_ns != self.last_vblank_ns => {
                    self.last_vblank_ns = fb.presented_ns;
                    self.observed_vblanks = self.observed_vblanks.saturating_add(1);
                }
                None => {
                    self.observed_vblanks = 0;
                    self.last_vblank_ns = 0;
                }
                _ => {}
            }
        }
        let now_ns = deadlib_platform::host_time::now_nanos();
        let frame_gap_ns = if self.last_call_ns != 0 {
            now_ns.saturating_sub(self.last_call_ns)
        } else {
            0
        };
        self.last_call_ns = now_ns;
        if should_arm_phase_gated(
            self.last,
            self.observed_vblanks,
            self.last_armed_ns,
            frame_gap_ns,
            now_ns,
            self.interval_ns,
        ) && window.request_presentation_feedback_at(now_ns)
        {
            self.last_armed_ns = now_ns;
        }
        self.last
    }

    pub fn latest(&mut self, window: &Window) -> Option<RefreshSample> {
        self.latest_feedback(window)
            .and_then(PresentationFeedback::refresh_sample)
    }
}
