//! Standalone experiment controller. The library exposes stage maps and a
//! predictor; actual application policy stays caller-owned.
use deadlib_render_backend_vulkan_preview::{
    CalibrationOutcome, DisplayClockCalibration, DisplayStage, PresentationFeedback, Renderer,
    cadence::Cadence,
    host_clock::{HostClock, HostInstantBridge},
    scanout::{HostEstimate, PresentationLag, ScanoutPredictor},
};
use std::time::{Duration, Instant};

#[derive(Clone, Copy, Debug, Default)]
pub struct CorrelatedFeedback {
    pub stage: Option<DisplayStage>,
    pub display_host_ns: u64,
    pub display_uncertainty_ns: u64,
    pub queue_host_ns: u64,
    pub queue_uncertainty_ns: u64,
}
#[derive(Clone, Copy, Debug)]
pub struct DisplayPrediction {
    pub base: HostEstimate,
    pub estimate: Option<HostEstimate>,
    stage: DisplayStage,
    generation: u64,
    refresh_ns: u64,
    pub instant: Instant,
}
#[derive(Clone, Copy)]
struct PendingPrediction {
    id: u64,
    plan: DisplayPrediction,
}
const PENDING: usize = 256;

pub struct Experiment {
    pub clock: HostClock,
    bridge: Option<HostInstantBridge>,
    pub predictor: ScanoutPredictor,
    queue_map: Option<DisplayClockCalibration>,
    lag: PresentationLag,
    pending: [Option<PendingPrediction>; PENDING],
    pub lag_matches: u64,
    stage: Option<DisplayStage>,
    generation: u64,
    max_error: u64,
    interval: Duration,
    next_calibration: Instant,
    pub samples: u64,
    pub accepted_samples: u64,
    pub rejected_samples: u64,
    pub max_deviation_ns: u64,
    pub maximum_cost_ns: u64,
    pub mapped: usize,
    pub queue_mapped: usize,
    pub phase_adjusted: usize,
    pub last_issue: Option<&'static str>,
}
impl Experiment {
    pub fn new(renderer: &Renderer, max_error: u64, interval: Duration) -> Option<Self> {
        let clock = HostClock::new()?;
        let status = renderer.display_feedback_status();
        if !status.collecting {
            return None;
        }
        let stage = [DisplayStage::FirstPixelVisible, DisplayStage::FirstPixelOut]
            .into_iter()
            .find(|&s| status.supports_stage(s));
        Some(Self {
            clock,
            bridge: None,
            predictor: ScanoutPredictor::new(max_error),
            queue_map: None,
            lag: PresentationLag::default(),
            pending: [None; PENDING],
            lag_matches: 0,
            stage,
            generation: renderer.swapchain_generation(),
            max_error,
            interval,
            next_calibration: Instant::now(),
            samples: 0,
            accepted_samples: 0,
            rejected_samples: 0,
            max_deviation_ns: 0,
            maximum_cost_ns: 0,
            mapped: 0,
            queue_mapped: 0,
            phase_adjusted: 0,
            last_issue: None,
        })
    }
    pub fn synchronize_generation(&mut self, renderer: &Renderer) {
        if self.generation != renderer.swapchain_generation() {
            self.generation = renderer.swapchain_generation();
            self.predictor.invalidate();
            self.lag.reset();
            self.pending.fill(None);
            self.queue_map = None;
            self.bridge = None;
            self.next_calibration = Instant::now();
            let status = renderer.display_feedback_status();
            self.stage = [DisplayStage::FirstPixelVisible, DisplayStage::FirstPixelOut]
                .into_iter()
                .find(|&s| status.supports_stage(s));
        }
    }
    pub fn reset_measurements(&mut self) {
        self.samples = 0;
        self.accepted_samples = 0;
        self.rejected_samples = 0;
        self.max_deviation_ns = 0;
        self.maximum_cost_ns = 0;
        self.mapped = 0;
        self.queue_mapped = 0;
        self.phase_adjusted = 0;
        self.lag_matches = 0;
    }
    pub fn calibration_due(&self, now: Instant) -> bool {
        now >= self.next_calibration
    }
    pub fn calibrate(&mut self, renderer: &Renderer) -> u64 {
        self.synchronize_generation(renderer);
        let start = Instant::now();
        self.bridge = self
            .clock
            .instant_bridge()
            .filter(|b| b.uncertainty_ns <= self.max_error);
        let status = renderer.display_feedback_status();
        self.update_refresh(status.refresh_duration_ns, status.refresh_interval_ns);
        if let Some(stage) = self.stage {
            self.samples += 1;
            match renderer.calibrate_display_clock(self.clock, stage) {
                Ok(CalibrationOutcome::Ready(sample)) => {
                    self.max_deviation_ns = self.max_deviation_ns.max(sample.max_deviation_ns);
                    let previous = self.predictor.calibration();
                    let had_lock = self.predictor.consistent_observations() != 0;
                    if self.predictor.update_calibration(sample) {
                        if previous.is_some_and(|p| !p.same_clock(sample))
                            || (had_lock && self.predictor.consistent_observations() == 0)
                        {
                            self.reset_lag();
                        }
                        self.accepted_samples += 1;
                        self.last_issue = None;
                    } else {
                        self.rejected_samples += 1;
                        self.last_issue = Some("calibration uncertainty above threshold");
                    }
                }
                Ok(CalibrationOutcome::Unavailable(reason)) => {
                    self.rejected_samples += 1;
                    self.last_issue = Some(reason);
                }
                Err(_) => {
                    self.rejected_samples += 1;
                    self.last_issue = Some("driver calibration query failed");
                }
            }
        } else {
            self.last_issue = Some("no supported pixel stage");
        }
        // Queue end is calibrated separately, even on stage-local devices.
        if status.supports_stage(DisplayStage::QueueOperationsEnd) {
            match renderer.calibrate_display_clock(self.clock, DisplayStage::QueueOperationsEnd) {
                Ok(CalibrationOutcome::Ready(sample))
                    if sample
                        .max_deviation_ns
                        .saturating_add(sample.host_resolution_ns)
                        <= self.max_error =>
                {
                    self.queue_map = Some(sample);
                }
                _ => {
                    self.queue_map = None;
                }
            }
        }
        let cost = start.elapsed().as_nanos().min(u128::from(u64::MAX)) as u64;
        self.maximum_cost_ns = self.maximum_cost_ns.max(cost);
        self.next_calibration = start + self.interval;
        cost
    }
    fn reset_lag(&mut self) {
        self.lag.reset();
        self.pending.fill(None);
    }
    fn update_refresh(&mut self, duration: u64, interval: u64) {
        let old = self.predictor.refresh_period_ns();
        self.predictor.set_refresh(duration, interval);
        let new = self.predictor.refresh_period_ns();
        if new == 0 || (old != 0 && old.abs_diff(new) > old / 200) {
            self.reset_lag();
        }
    }
    pub fn register(&mut self, id: u64, plan: DisplayPrediction) {
        self.pending[id as usize % PENDING] = Some(PendingPrediction { id, plan });
    }
    pub fn consume(
        &mut self,
        renderer: &Renderer,
        records: &[PresentationFeedback],
        correlated: &mut [CorrelatedFeedback],
    ) {
        correlated.fill(CorrelatedFeedback::default());
        self.synchronize_generation(renderer);
        let status = renderer.display_feedback_status();
        self.update_refresh(status.refresh_duration_ns, status.refresh_interval_ns);
        let Some(now) = self.clock.now_ns() else {
            return;
        };
        for (r, dst) in records.iter().zip(correlated) {
            *dst = CorrelatedFeedback::default();
            let was_locked = self.predictor.consistent_observations() >= 3;
            let observed = self.predictor.observe(*r, now);
            if observed && was_locked && self.predictor.consistent_observations() < 3 {
                self.reset_lag();
            }
            if let Some(map) = self.predictor.calibration()
                && let Some(estimate) = map.estimate(*r)
                && estimate.uncertainty_ns <= self.max_error
                && estimate.host_ns <= now.saturating_add(estimate.uncertainty_ns)
            {
                dst.stage = Some(map.stage);
                dst.display_host_ns = estimate.host_ns;
                dst.display_uncertainty_ns = estimate.uncertainty_ns;
                self.mapped += 1;
                if let Some(pending) = self.pending[r.id as usize % PENDING]
                    && pending.id == r.id
                    && pending.plan.generation == r.swapchain_generation
                    && pending.plan.stage == map.stage
                {
                    self.pending[r.id as usize % PENDING] = None;
                    self.lag
                        .observe(pending.plan.base, estimate, pending.plan.refresh_ns);
                    self.lag_matches += 1;
                }
            }
            if let Some(map) = self.queue_map
                && let Some(estimate) = map.estimate(*r)
                && estimate.uncertainty_ns <= self.max_error
                && estimate.host_ns <= now.saturating_add(estimate.uncertainty_ns)
            {
                dst.queue_host_ns = estimate.host_ns;
                dst.queue_uncertainty_ns = estimate.uncertainty_ns;
                self.queue_mapped += 1;
            }
        }
    }
    pub fn slew(
        &mut self,
        cadence: &mut Cadence,
        rate: u64,
        lead_ns: u64,
        max_slew_ns: u64,
    ) -> Option<i64> {
        if lead_ns >= self.predictor.refresh_period_ns() {
            return None;
        }
        let bridge = self.bridge?;
        let now = self.clock.now_ns()?;
        let target = bridge.host_at(cadence.next_target())?;
        let correction =
            self.predictor
                .phase_correction(now, target, lead_ns, rate, max_slew_ns)?;
        if cadence.adjust_phase_ns(correction) {
            self.phase_adjusted += usize::from(correction != 0);
            Some(correction)
        } else {
            None
        }
    }
    /// Only project a scene when the intended phase is close to the target
    /// lead and the actual wake has sufficient remaining time. Otherwise the
    /// original audio sample time is used, never a guessed display time.
    pub fn prediction(
        &self,
        wake_target: Instant,
        rate: u64,
        lead_ns: u64,
    ) -> Option<DisplayPrediction> {
        if lead_ns >= self.predictor.refresh_period_ns() {
            return None;
        }
        let bridge = self.bridge?;
        let now = self.clock.now_ns()?;
        let target = bridge.host_at(wake_target)?;
        let mut estimate = self
            .predictor
            .nearest(now, target.checked_add(lead_ns)?, rate)?;
        estimate.uncertainty_ns = estimate
            .uncertainty_ns
            .saturating_add(bridge.uncertainty_ns);
        if estimate.uncertainty_ns > self.max_error {
            return None;
        }
        let lead = estimate.host_ns.checked_sub(target)?;
        let remaining = estimate.host_ns.checked_sub(now)?;
        // Permit a small phase acquisition error but never project across an
        // uncertain refresh cycle. Require at least a half-lead of work time.
        if lead.abs_diff(lead_ns) > self.max_error.saturating_add(estimate.uncertainty_ns)
            || remaining < lead_ns / 2 + estimate.uncertainty_ns
        {
            return None;
        }
        let refresh_ns = self.predictor.refresh_period_ns();
        let cal = self.predictor.calibration()?;
        Some(DisplayPrediction {
            instant: bridge.instant_at(estimate.host_ns)?,
            base: estimate,
            estimate: self.lag.project(estimate, now, refresh_ns, self.max_error),
            stage: cal.stage,
            generation: cal.swapchain_generation,
            refresh_ns,
        })
    }
    pub fn summary(&self) {
        println!(
            "clock calibration: stage={:?} samples={} accepted={} rejected={} max_driver_deviation_ns={} max_query_us={:.2} consistent={} mapped_display={} mapped_queue={} phase_adjusted={} last_issue={:?}",
            self.stage,
            self.samples,
            self.accepted_samples,
            self.rejected_samples,
            self.max_deviation_ns,
            self.maximum_cost_ns as f64 / 1000.,
            self.predictor.consistent_observations(),
            self.mapped,
            self.queue_mapped,
            self.phase_adjusted,
            self.last_issue
        );
        println!(
            "lag model matches={} current={:?}",
            self.lag_matches,
            self.clock.now_ns().and_then(|n| self.lag.estimate(n))
        );
        if let Some(sample) = self.predictor.calibration() {
            println!("last display clock calibration={sample:?}");
        }
    }
}
