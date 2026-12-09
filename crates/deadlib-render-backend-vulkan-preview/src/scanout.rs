//! Optional display-phase prediction. No timestamp from the render queue is
//! ever substituted for a display observation, and no prediction changes song time.
use crate::{PresentationFeedback, TimeDomain, vk::*};
const MAX_CALIBRATION_SPAN_NS: u64 = 1_000_000_000;
const MAX_OBSERVATION_AGE_NS: u64 = 500_000_000;
// Conservative assumed oscillator rate envelope (1,000 ppm), not a hard
// device guarantee. Recalibrate frequently; stale/unstable samples fail shut.
const DRIFT_DENOM: u64 = 1000;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DisplayStage {
    QueueOperationsEnd,
    RequestDequeued,
    FirstPixelOut,
    FirstPixelVisible,
}
impl DisplayStage {
    pub(crate) const fn raw(self) -> u32 {
        match self {
            Self::QueueOperationsEnd => VK_PRESENT_STAGE_QUEUE_OPERATIONS_END_BIT_EXT,
            Self::RequestDequeued => VK_PRESENT_STAGE_REQUEST_DEQUEUED_BIT_EXT,
            Self::FirstPixelOut => VK_PRESENT_STAGE_IMAGE_FIRST_PIXEL_OUT_BIT_EXT,
            Self::FirstPixelVisible => VK_PRESENT_STAGE_IMAGE_FIRST_PIXEL_VISIBLE_BIT_EXT,
        }
    }
    pub const fn timestamp(self, feedback: PresentationFeedback) -> u64 {
        match self {
            Self::QueueOperationsEnd => feedback.queue_end_ns,
            Self::RequestDequeued => feedback.request_dequeued_ns,
            Self::FirstPixelOut => feedback.first_pixel_out_ns,
            Self::FirstPixelVisible => feedback.first_pixel_visible_ns,
        }
    }
    pub const fn is_display(self) -> bool {
        matches!(self, Self::FirstPixelOut | Self::FirstPixelVisible)
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DisplayClockCalibration {
    pub swapchain_generation: u64,
    pub domain: TimeDomain,
    pub domain_id: u64,
    pub stage: DisplayStage,
    pub display_ns: u64,
    pub host_ns: u64,
    pub max_deviation_ns: u64,
    /// Native host clock tick quantization, separate from the driver's bound.
    pub host_resolution_ns: u64,
    pub sampled_at_host_ns: u64,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CalibrationOutcome {
    Ready(DisplayClockCalibration),
    Unavailable(&'static str),
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct HostEstimate {
    pub host_ns: u64,
    /// Driver's reported maximum calibration deviation plus a conservative
    /// extrapolation allowance. Not a guaranteed bound on physical photons.
    pub uncertainty_ns: u64,
}
impl DisplayClockCalibration {
    pub fn same_clock(self, other: Self) -> bool {
        self.swapchain_generation == other.swapchain_generation
            && self.domain == other.domain
            && self.domain_id == other.domain_id
            && self.stage == other.stage
    }
    pub fn estimate_stamp(self, display_ns: u64) -> Option<HostEstimate> {
        if display_ns == 0 || self.display_ns == 0 || self.host_ns == 0 {
            return None;
        }
        let delta = i128::from(display_ns) - i128::from(self.display_ns);
        let span = delta.unsigned_abs();
        if span > u128::from(MAX_CALIBRATION_SPAN_NS) {
            return None;
        }
        Some(HostEstimate {
            host_ns: u64::try_from(i128::from(self.host_ns) + delta).ok()?,
            uncertainty_ns: self
                .max_deviation_ns
                .saturating_add((span as u64).div_ceil(DRIFT_DENOM))
                .saturating_add(self.host_resolution_ns.max(1)),
        })
    }
    pub fn estimate(self, feedback: PresentationFeedback) -> Option<HostEstimate> {
        if feedback.swapchain_generation != self.swapchain_generation
            || feedback.domain != self.domain
            || feedback.domain_id != self.domain_id
        {
            return None;
        }
        self.estimate_stamp(self.stage.timestamp(feedback))
    }
}
#[derive(Clone, Copy, Debug)]
struct Observation {
    id: u64,
    stamp_ns: u64,
}
/// Trust only recent, mutually consistent display-stage observations.
#[derive(Clone, Debug)]
pub struct ScanoutPredictor {
    calibration: Option<DisplayClockCalibration>,
    observation: Option<Observation>,
    refresh_ns: u64,
    consistent: u32,
    max_error_ns: u64,
}
impl ScanoutPredictor {
    pub fn new(max_error_ns: u64) -> Self {
        Self {
            calibration: None,
            observation: None,
            refresh_ns: 0,
            consistent: 0,
            max_error_ns,
        }
    }
    pub fn invalidate(&mut self) {
        self.calibration = None;
        self.observation = None;
        self.consistent = 0;
    }
    /// Fixed-refresh only. VRR, unstable/unknown timings or a refresh change
    /// invalidate the phase. No invented refresh period on unsupported surfaces.
    pub fn set_refresh(&mut self, duration: u64, interval: u64) {
        let period = if duration == interval && (1_000_000..=100_000_000).contains(&interval) {
            interval
        } else {
            0
        };
        if period == 0
            || self.refresh_ns == 0
            || period.abs_diff(self.refresh_ns) > self.refresh_ns / 200
        {
            self.observation = None;
            self.consistent = 0;
        }
        self.refresh_ns = period;
    }
    pub fn refresh_period_ns(&self) -> u64 {
        self.refresh_ns
    }
    pub fn calibration(&self) -> Option<DisplayClockCalibration> {
        self.calibration
    }
    pub fn update_calibration(&mut self, sample: DisplayClockCalibration) -> bool {
        if !sample.stage.is_display()
            || sample.display_ns == 0
            || sample.host_ns == 0
            || sample
                .max_deviation_ns
                .saturating_add(sample.host_resolution_ns)
                > self.max_error_ns
        {
            return false;
        }
        if let Some(old) = self.calibration {
            let coherent = old.same_clock(sample)
                && old.estimate_stamp(sample.display_ns).is_some_and(|p| {
                    p.host_ns.abs_diff(sample.host_ns)
                        <= p.uncertainty_ns
                            .saturating_add(sample.max_deviation_ns)
                            .saturating_add(20_000)
                });
            if !coherent {
                self.observation = None;
                self.consistent = 0;
            }
        }
        self.calibration = Some(sample);
        true
    }
    pub fn observe(&mut self, feedback: PresentationFeedback, now_ns: u64) -> bool {
        let Some(cal) = self.calibration else {
            return false;
        };
        let Some(estimate) = cal.estimate(feedback) else {
            return false;
        };
        if self.refresh_ns == 0
            || estimate.uncertainty_ns > self.max_error_ns
            || estimate.host_ns > now_ns.saturating_add(estimate.uncertainty_ns)
            || now_ns.saturating_sub(estimate.host_ns) > MAX_OBSERVATION_AGE_NS
        {
            return false;
        }
        let stamp_ns = cal.stage.timestamp(feedback);
        if let Some(old) = self.observation {
            if feedback.id <= old.id || stamp_ns <= old.stamp_ns {
                return false;
            }
            let delta = stamp_ns - old.stamp_ns;
            let cycles = delta.saturating_add(self.refresh_ns / 2) / self.refresh_ns;
            let error = delta.abs_diff(cycles.saturating_mul(self.refresh_ns));
            // Timestamp deltas use the same stage clock; missed refreshes
            // may be integer multiples but off-phase timestamps reset lock.
            if cycles >= 1 && error <= 100_000u64.saturating_add(delta / DRIFT_DENOM) {
                self.consistent = self.consistent.saturating_add(1);
            } else {
                self.consistent = 1;
            }
        } else {
            self.consistent = 1;
        }
        self.observation = Some(Observation {
            id: feedback.id,
            stamp_ns,
        });
        true
    }
    pub fn consistent_observations(&self) -> u32 {
        self.consistent
    }
    fn basis(
        &self,
        now_ns: u64,
        rate_millihz: u64,
    ) -> Option<(DisplayClockCalibration, Observation)> {
        if rate_millihz == 0 || self.consistent < 3 || self.refresh_ns == 0 {
            return None;
        }
        let cal = self.calibration?;
        if now_ns.saturating_sub(cal.sampled_at_host_ns) > MAX_OBSERVATION_AGE_NS {
            return None;
        }
        let observed = self.observation?;
        let p = cal.estimate_stamp(observed.stamp_ns)?;
        if p.uncertainty_ns > self.max_error_ns
            || now_ns.saturating_sub(p.host_ns) > MAX_OBSERVATION_AGE_NS
        {
            return None;
        }
        let requested_period = 1_000_000_000_000u64 / rate_millihz;
        let divisor = (requested_period + self.refresh_ns / 2) / self.refresh_ns;
        if !(1..=16).contains(&divisor)
            || requested_period.abs_diff(divisor * self.refresh_ns) > requested_period / 200
        {
            return None;
        }
        Some((cal, observed))
    }
    fn predicted(
        &self,
        now_ns: u64,
        ideal_host_ns: u64,
        rate_millihz: u64,
        after: bool,
    ) -> Option<HostEstimate> {
        let (cal, obs) = self.basis(now_ns, rate_millihz)?;
        let ideal_display =
            i128::from(cal.display_ns) + i128::from(ideal_host_ns) - i128::from(cal.host_ns);
        let delta = ideal_display - i128::from(obs.stamp_ns);
        let p = i128::from(self.refresh_ns);
        let cycles = if after {
            (delta + p - 1).div_euclid(p)
        } else {
            (delta + p / 2).div_euclid(p)
        };
        let stamp = u64::try_from(i128::from(obs.stamp_ns) + cycles * p).ok()?;
        let estimate = cal.estimate_stamp(stamp)?;
        (estimate.uncertainty_ns <= self.max_error_ns).then_some(estimate)
    }
    /// Locate the display refresh nearest an intended wake+lead timestamp
    /// to gradually align the absolute CPU cadence, not jump its phase.
    pub fn nearest(
        &self,
        now_ns: u64,
        ideal_host_ns: u64,
        rate_millihz: u64,
    ) -> Option<HostEstimate> {
        self.predicted(now_ns, ideal_host_ns, rate_millihz, false)
    }
    /// Estimate the earliest display phase after the specified host time.
    pub fn at_or_after(
        &self,
        now_ns: u64,
        earliest_host_ns: u64,
        rate_millihz: u64,
    ) -> Option<HostEstimate> {
        self.predicted(now_ns, earliest_host_ns, rate_millihz, true)
    }
    /// Limit wake phase adjustment; does not alter music or input timestamps.
    pub fn phase_correction(
        &self,
        now_ns: u64,
        ideal_render_ns: u64,
        lead_ns: u64,
        rate_millihz: u64,
        max_slew_ns: u64,
    ) -> Option<i64> {
        let desired = self.nearest(now_ns, ideal_render_ns.checked_add(lead_ns)?, rate_millihz)?;
        let render = desired
            .host_ns
            .checked_sub(lead_ns.checked_add(desired.uncertainty_ns)?)?;
        let delta = i128::from(render) - i128::from(ideal_render_ns);
        i64::try_from(delta.clamp(
            -i128::from(max_slew_ns.min(i64::MAX as u64)),
            i128::from(max_slew_ns.min(i64::MAX as u64)),
        ))
        .ok()
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    fn cal() -> DisplayClockCalibration {
        DisplayClockCalibration {
            swapchain_generation: 1,
            domain: TimeDomain::PresentStageLocal,
            domain_id: 9,
            stage: DisplayStage::FirstPixelOut,
            display_ns: 10_000_000_000,
            host_ns: 20_000_000_000,
            max_deviation_ns: 1000,
            host_resolution_ns: 1,
            sampled_at_host_ns: 20_000_000_000,
        }
    }
    fn record(id: u64, stamp: u64) -> PresentationFeedback {
        PresentationFeedback {
            id,
            swapchain_generation: 1,
            domain: TimeDomain::PresentStageLocal,
            domain_id: 9,
            first_pixel_out_ns: stamp,
            ..PresentationFeedback::default()
        }
    }
    #[test]
    fn domain_generation_and_uncertainty_are_explicit() {
        let map = cal();
        let f = record(1, 9_990_000_000);
        assert_eq!(
            map.estimate(f),
            Some(HostEstimate {
                host_ns: 19_990_000_000,
                uncertainty_ns: 11_001
            })
        );
        assert!(
            map.estimate(PresentationFeedback {
                swapchain_generation: 2,
                ..f
            })
            .is_none()
        );
        assert!(
            map.estimate(PresentationFeedback {
                first_pixel_out_ns: 0,
                queue_end_ns: f.first_pixel_out_ns,
                ..f
            })
            .is_none()
        );
        assert!(map.estimate_stamp(8_000_000_000).is_none());
    }
    #[test]
    fn stable_phase_rejects_vrr_stale_and_incompatible_rate() {
        let mut p = ScanoutPredictor::new(250_000);
        p.set_refresh(4_166_667, 4_166_667);
        assert!(p.update_calibration(cal()));
        let now = 20_020_000_000;
        for i in 0..3 {
            assert!(p.observe(record(i + 1, 10_000_000_000 + i * 4_166_667), now));
        }
        let next = p.at_or_after(now, 20_022_000_000, 240_000).unwrap();
        assert_eq!(next.host_ns, 20_025_000_002);
        assert!(p.at_or_after(now, 20_022_000_000, 200_000).is_none());
        assert!(
            p.at_or_after(20_600_000_000, 20_605_000_000, 240_000)
                .is_none()
        );
        let slewed = p
            .phase_correction(now, 20_023_500_000, 1_000_000, 240_000, 100_000)
            .unwrap();
        assert_eq!(slewed, 100_000);
        p.set_refresh(4_166_667, u64::MAX);
        assert!(p.at_or_after(now, 20_022_000_000, 240_000).is_none());
    }
    #[test]
    fn new_clock_and_inconsistent_phase_remove_lock() {
        let mut p = ScanoutPredictor::new(250_000);
        p.set_refresh(4_000_000, 4_000_000);
        p.update_calibration(cal());
        for i in 0..3 {
            p.observe(
                record(i + 1, 10_000_000_000 + i * 4_000_000),
                20_020_000_000,
            );
        }
        assert!(p.consistent_observations() >= 3);
        p.observe(record(4, 10_010_000_000), 20_020_000_000);
        assert_eq!(p.consistent_observations(), 1);
        p.update_calibration(DisplayClockCalibration {
            swapchain_generation: 2,
            ..cal()
        });
        assert_eq!(p.consistent_observations(), 0);
    }
}

// The presentation engine can add one or more whole refresh cycles even
// after the frame is ready. Learn that discrete delay from matched IDs;
// never use an assumed queue depth or train on missing timestamps.
const LAG_WINDOW: usize = 32;
const INVALID_LAG: u8 = 255;
const MAX_LAG_CYCLES: usize = 8;
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LagEstimate {
    pub cycles: u8,
    pub agreeing: usize,
    pub observations: usize,
    pub residual_ns: u64,
}
#[derive(Clone, Copy, Debug)]
struct LagObservation {
    cycles: u8,
    residual_ns: u32,
}
impl Default for LagObservation {
    fn default() -> Self {
        Self {
            cycles: INVALID_LAG,
            residual_ns: 0,
        }
    }
}
#[derive(Clone, Debug)]
pub struct PresentationLag {
    history: [LagObservation; LAG_WINDOW],
    next: usize,
    count: usize,
    estimate: Option<LagEstimate>,
    last_display_ns: u64,
    period_ns: u64,
}
impl Default for PresentationLag {
    fn default() -> Self {
        Self {
            history: [LagObservation::default(); LAG_WINDOW],
            next: 0,
            count: 0,
            estimate: None,
            last_display_ns: 0,
            period_ns: 0,
        }
    }
}
impl PresentationLag {
    pub fn reset(&mut self) {
        *self = Self::default();
    }
    pub fn observe(&mut self, base: HostEstimate, actual: HostEstimate, refresh_ns: u64) {
        if !(1_000_000..=100_000_000).contains(&refresh_ns) {
            self.reset();
            return;
        }
        if self.period_ns != 0 && refresh_ns.abs_diff(self.period_ns) > self.period_ns / 200 {
            self.reset();
        }
        self.period_ns = refresh_ns;
        if actual.host_ns <= self.last_display_ns {
            return;
        }
        self.last_display_ns = actual.host_ns;
        let delta = i128::from(actual.host_ns) - i128::from(base.host_ns);
        let period = i128::from(refresh_ns);
        let cycles = (delta + period / 2).div_euclid(period);
        let residual = (delta - cycles * period).unsigned_abs();
        let tolerance = base
            .uncertainty_ns
            .saturating_add(actual.uncertainty_ns)
            .saturating_add(100_000)
            .min(refresh_ns / 4);
        let observation = if (0..=MAX_LAG_CYCLES as i128).contains(&cycles)
            && residual <= u128::from(tolerance)
        {
            LagObservation {
                cycles: cycles as u8,
                residual_ns: residual as u32,
            }
        } else {
            LagObservation::default()
        };
        self.history[self.next] = observation;
        self.next = (self.next + 1) % LAG_WINDOW;
        self.count = (self.count + 1).min(LAG_WINDOW);
        let mut counts = [0usize; MAX_LAG_CYCLES + 1];
        let mut residuals = [0u32; MAX_LAG_CYCLES + 1];
        for sample in &self.history[..self.count] {
            if sample.cycles != INVALID_LAG {
                let i = sample.cycles as usize;
                counts[i] += 1;
                residuals[i] = residuals[i].max(sample.residual_ns);
            }
        }
        let (mode, agreeing) = counts
            .into_iter()
            .enumerate()
            .max_by_key(|&(_, n)| n)
            .unwrap();
        // Enforce consensus AND recent agreement: a changed compositor or
        // queue state stops prediction promptly instead of coasting on old data.
        let recent = (1..=3)
            .all(|i| self.history[(self.next + LAG_WINDOW - i) % LAG_WINDOW].cycles == mode as u8);
        self.estimate =
            (self.count >= 8 && agreeing * 5 >= self.count * 4 && recent).then_some(LagEstimate {
                cycles: mode as u8,
                agreeing,
                observations: self.count,
                residual_ns: u64::from(residuals[mode]),
            });
    }
    pub fn estimate(&self, now_ns: u64) -> Option<LagEstimate> {
        if now_ns.saturating_sub(self.last_display_ns) > MAX_OBSERVATION_AGE_NS {
            return None;
        }
        self.estimate
    }
    pub fn project(
        &self,
        base: HostEstimate,
        now_ns: u64,
        refresh_ns: u64,
        max_error_ns: u64,
    ) -> Option<HostEstimate> {
        let model = self.estimate(now_ns)?;
        if self.period_ns == 0 || refresh_ns.abs_diff(self.period_ns) > self.period_ns / 200 {
            return None;
        }
        let delay = refresh_ns.checked_mul(u64::from(model.cycles))?;
        let uncertainty_ns = base
            .uncertainty_ns
            .saturating_add(model.residual_ns)
            .saturating_add(delay.div_ceil(DRIFT_DENOM));
        if uncertainty_ns > max_error_ns {
            return None;
        }
        Some(HostEstimate {
            host_ns: base.host_ns.checked_add(delay)?,
            uncertainty_ns,
        })
    }
}
#[cfg(test)]
mod lag_tests {
    use super::*;
    fn est(host_ns: u64) -> HostEstimate {
        HostEstimate {
            host_ns,
            uncertainty_ns: 20_000,
        }
    }
    #[test]
    fn learns_two_refreshes_but_does_not_guess_or_hide_change() {
        let period = 4_166_667;
        let mut lag = PresentationLag::default();
        let mut t = 100_000_000;
        for _ in 0..7 {
            lag.observe(est(t), est(t + 2 * period + 1000), period);
            t += period;
        }
        assert!(lag.estimate(t).is_none());
        lag.observe(est(t), est(t + 2 * period - 2000), period);
        assert_eq!(lag.estimate(t + 2 * period).unwrap().cycles, 2);
        assert_eq!(
            lag.project(est(t + 3 * period), t + 2 * period, period, 250_000)
                .unwrap()
                .host_ns,
            t + 5 * period
        );
        t += period;
        lag.observe(est(t), est(t + 3 * period), period);
        assert!(lag.estimate(t + 3 * period).is_none());
        for _ in 0..32 {
            t += period;
            lag.observe(est(t), est(t + 3 * period), period);
        }
        assert_eq!(lag.estimate(t + 3 * period).unwrap().cycles, 3);
        assert!(lag.estimate(t + 3 * period + 600_000_000).is_none());
        lag.reset();
        assert!(lag.estimate(t).is_none());
    }
}
