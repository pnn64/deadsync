//! When each rendered frame reaches the listener, as one fitted line.
//!
//! Every output callback reports an anchor: the host time at which the first
//! frame of its buffer is heard. Single anchors jitter with the callback's
//! wake-up delay and the driver's position granularity, but the device plays
//! frames at a constant rate. [`DeviceClockFit`] therefore fits a straight line
//! through the last 16 seconds of anchors by least squares, and every reader
//! evaluates that line: `frame(t) = frame + (t - nanos) * frames_per_ns`. The
//! fit keeps exact integer sums, so each callback costs the same small amount.
//!
//! An anchor far from the line is a miss: farther than eight times the recent
//! jitter, clamped to 0.5-2 ms. Isolated misses are wake-up spikes and are left
//! out of the fit. Consecutive misses mean the timeline itself moved (an
//! underrun, a restarted device), so the fit restarts from the new anchors.
//! Until enough anchors exist to measure the device's own rate, the fit uses the
//! nominal sample rate and only averages the offset.

use crate::{CallbackClockSource, music_total_frames};
use std::sync::atomic::{AtomicU8, AtomicU64, Ordering, fence};
use std::time::Instant;

/// Anchors older than this leave the fit. Long enough to average noisy
/// backends; device clocks drift far too slowly for it to lag.
const FIT_SPAN_NS: u64 = 16_000_000_000;
/// Ring capacity: 16 s of 2 ms callbacks. Faster callbacks shorten the span.
const FIT_CAPACITY: usize = 8_192;
/// Fewer anchors than this keep the nominal rate. A slope from a few jittered
/// anchors would amplify their jitter when extrapolated.
const MIN_SLOPE_ANCHORS: usize = 64;
/// A miss lies farther from the line than this many jitters...
const MISS_JITTERS: f64 = 8.0;
/// ...but at least this far, and at most `MAX_MISS_NS` (also used while warming up).
const MIN_MISS_NS: f64 = 500_000.0;
const MAX_MISS_NS: f64 = 2_000_000.0;
/// Consecutive misses that restart the fit on the new timeline.
const RESTART_MISSES: u32 = 3;
/// Frames past the origin before the sums are rebased (a day at 48 kHz),
/// keeping every product far inside `i128`.
const REBASE_FRAMES: u64 = 1 << 32;
/// Fitted rates further than this from nominal are rejected as noise.
const MAX_RATE_ERROR: f64 = 0.01;
/// Callbacks over which the reported anchor jitter is smoothed.
const JITTER_SMOOTHING: f64 = 64.0;

/// A device frame, the host time at which it is heard, and the device rate.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DeviceClockLine {
    pub frame: u64,
    /// Host nanoseconds in the clock named by the callback's [`CallbackClockSource`].
    pub nanos: u64,
    pub frames_per_ns: f64,
}

impl DeviceClockLine {
    /// The fractional device frame heard at `at_nanos`.
    #[inline(always)]
    #[must_use]
    pub fn frame_at(self, at_nanos: u64) -> f64 {
        let elapsed_ns = at_nanos.wrapping_sub(self.nanos) as i64 as f64;
        elapsed_ns.mul_add(self.frames_per_ns, self.frame as f64)
    }

    /// How far `nanos` lies from this line's time for `frame`.
    #[inline(always)]
    fn miss_ns(self, frame: u64, nanos: u64) -> f64 {
        let frames = frame.wrapping_sub(self.frame) as i64 as f64;
        let elapsed_ns = nanos.wrapping_sub(self.nanos) as i64 as f64;
        elapsed_ns - frames / self.frames_per_ns
    }
}

/// The published device clock as one reader sees it.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct DeviceClockSnapshot {
    /// `None` until a callback has reported an anchor.
    pub line: Option<DeviceClockLine>,
    /// Frames rendered so far. No later frame can be heard yet.
    pub total_frames: u64,
    /// RMS distance of recent anchors from the line: the backend's timing noise
    /// before fitting.
    pub anchor_jitter_ns: f64,
}

impl DeviceClockSnapshot {
    /// Frames of the track starting at `start_frame` that have been heard at
    /// `at_nanos`. Never past the rendered audio and never negative.
    #[inline(always)]
    #[must_use]
    pub fn track_frames_at(self, start_frame: u64, at_nanos: u64) -> f64 {
        let rendered = self.total_frames as f64;
        let heard = self
            .line
            .map_or(rendered, |line| line.frame_at(at_nanos).min(rendered));
        heard.max(start_frame as f64) - start_frame as f64
    }
}

/// Integer sums of the anchors in the fit, measured from the first anchor after
/// a restart. They are exact, so removing an anchor undoes adding it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct AnchorSums {
    x: i128,
    y: i128,
    xx: i128,
    xy: i128,
}

impl AnchorSums {
    fn add(&mut self, (x, y): (i128, i128)) {
        self.x += x;
        self.y += y;
        self.xx += x * x;
        self.xy += x * y;
    }

    fn remove(&mut self, (x, y): (i128, i128)) {
        self.x -= x;
        self.y -= y;
        self.xx -= x * x;
        self.xy -= x * y;
    }
}

/// Least-squares line through the last [`FIT_SPAN_NS`] of callback anchors.
///
/// Owned by the render callback. Allocation-free after construction, with a
/// fixed amount of work per callback.
pub struct DeviceClockFit {
    nominal_ns_per_frame: f64,
    /// `(frame, nanos)` ring, oldest at `head`.
    anchors: Box<[(u64, u64)]>,
    head: usize,
    len: usize,
    origin: (u64, u64),
    sums: AnchorSums,
    newest: (u64, u64),
    source: Option<CallbackClockSource>,
    line: Option<DeviceClockLine>,
    misses: u32,
    /// Smoothed squared distance of accepted anchors from the previous line.
    jitter_sq_ns: f64,
}

impl DeviceClockFit {
    #[must_use]
    pub fn new(sample_rate_hz: u32) -> Self {
        Self {
            nominal_ns_per_frame: 1e9 / f64::from(sample_rate_hz.max(1)),
            anchors: vec![(0, 0); FIT_CAPACITY].into_boxed_slice(),
            head: 0,
            len: 0,
            origin: (0, 0),
            sums: AnchorSums::default(),
            newest: (0, 0),
            source: None,
            line: None,
            misses: 0,
            jitter_sq_ns: 0.0,
        }
    }

    /// Forgets every anchor, for example when the device stream restarts.
    pub fn restart(&mut self) {
        self.head = 0;
        self.len = 0;
        self.sums = AnchorSums::default();
        self.source = None;
        self.line = None;
        self.misses = 0;
        self.jitter_sq_ns = 0.0;
    }

    /// The current line, if any anchor has been accepted.
    #[inline(always)]
    #[must_use]
    pub const fn line(&self) -> Option<DeviceClockLine> {
        self.line
    }

    /// RMS distance of recent anchors from the line they joined, in nanoseconds.
    #[inline(always)]
    #[must_use]
    pub fn anchor_jitter_ns(&self) -> f64 {
        self.jitter_sq_ns.sqrt()
    }

    /// Adds the anchor for `frame` and returns the refitted line, or `None`
    /// when the anchor was not used (zero, or an isolated miss).
    pub fn observe(
        &mut self,
        frame: u64,
        anchor_nanos: u64,
        source: CallbackClockSource,
    ) -> Option<DeviceClockLine> {
        if anchor_nanos == 0 {
            return None;
        }
        if self.source != Some(source) {
            self.restart();
            self.source = Some(source);
        } else if let Some(line) = self.line {
            let miss_ns = line.miss_ns(frame, anchor_nanos);
            if miss_ns.abs() > self.miss_limit_ns() {
                self.misses += 1;
                if self.misses < RESTART_MISSES {
                    return None;
                }
                self.restart();
                self.source = Some(source);
            } else {
                self.misses = 0;
                self.jitter_sq_ns +=
                    miss_ns.mul_add(miss_ns, -self.jitter_sq_ns) / JITTER_SMOOTHING;
            }
        }
        self.push(frame, anchor_nanos);
        let line = self.fit();
        self.line = Some(line);
        Some(line)
    }

    /// Eight jitters, clamped; the widest limit until the jitter is known.
    fn miss_limit_ns(&self) -> f64 {
        if self.len < MIN_SLOPE_ANCHORS {
            return MAX_MISS_NS;
        }
        (MISS_JITTERS * self.anchor_jitter_ns()).clamp(MIN_MISS_NS, MAX_MISS_NS)
    }

    /// Exact offsets from the first anchor after the last restart.
    fn relative(&self, (frame, nanos): (u64, u64)) -> (i128, i128) {
        (
            i128::from(frame) - i128::from(self.origin.0),
            i128::from(nanos) - i128::from(self.origin.1),
        )
    }

    fn push(&mut self, frame: u64, nanos: u64) {
        if self.len == 0 {
            self.origin = (frame, nanos);
        }
        if self.len == FIT_CAPACITY {
            self.pop_oldest();
        }
        if frame.wrapping_sub(self.origin.0) > REBASE_FRAMES {
            self.rebase();
        }
        self.sums.add(self.relative((frame, nanos)));
        self.anchors[(self.head + self.len) % FIT_CAPACITY] = (frame, nanos);
        self.len += 1;
        self.newest = (frame, nanos);
        while self.len > 1 && nanos.saturating_sub(self.anchors[self.head].1) > FIT_SPAN_NS {
            self.pop_oldest();
        }
    }

    /// Measures the sums from the oldest anchor again. Runs about once a day.
    fn rebase(&mut self) {
        self.origin = self.anchors[self.head];
        self.sums = AnchorSums::default();
        for index in 0..self.len {
            let anchor = self.anchors[(self.head + index) % FIT_CAPACITY];
            self.sums.add(self.relative(anchor));
        }
    }

    fn pop_oldest(&mut self) {
        self.sums.remove(self.relative(self.anchors[self.head]));
        self.head = (self.head + 1) % FIT_CAPACITY;
        self.len -= 1;
    }

    fn fit(&self) -> DeviceClockLine {
        let n = self.len as i128;
        let sums = self.sums;
        let nominal = self.nominal_ns_per_frame;
        let ns_per_frame = if self.len >= MIN_SLOPE_ANCHORS {
            // Both differences are exact in i128 before the one rounding division.
            let var_x = n * sums.xx - sums.x * sums.x;
            let cov_xy = n * sums.xy - sums.x * sums.y;
            let slope = cov_xy as f64 / var_x as f64;
            if var_x > 0 && (slope / nominal - 1.0).abs() <= MAX_RATE_ERROR {
                slope
            } else {
                nominal
            }
        } else {
            nominal
        };
        let (mean_x, mean_y) = (sums.x as f64 / n as f64, sums.y as f64 / n as f64);
        let (newest_x, _) = self.relative(self.newest);
        // The fitted time of the newest frame, where readers evaluate the line.
        let fitted_y = ns_per_frame.mul_add(newest_x as f64 - mean_x, mean_y);
        let nanos = i128::from(self.origin.1) + fitted_y.round() as i128;
        DeviceClockLine {
            frame: self.newest.0,
            nanos: nanos.clamp(1, i128::from(u64::MAX)) as u64,
            frames_per_ns: ns_per_frame.recip(),
        }
    }
}

/// Single-writer seqlock holding the published line.
pub struct DeviceClockCell {
    seq: AtomicU64,
    source: AtomicU8,
    frame: AtomicU64,
    /// Zero until the first line is published.
    nanos: AtomicU64,
    frames_per_ns_bits: AtomicU64,
    anchor_jitter_ns_bits: AtomicU64,
}

impl Default for DeviceClockCell {
    fn default() -> Self {
        Self::new()
    }
}

impl DeviceClockCell {
    #[must_use]
    pub const fn new() -> Self {
        Self {
            seq: AtomicU64::new(0),
            source: AtomicU8::new(CallbackClockSource::Instant as u8),
            frame: AtomicU64::new(0),
            nanos: AtomicU64::new(0),
            frames_per_ns_bits: AtomicU64::new(0),
            anchor_jitter_ns_bits: AtomicU64::new(0),
        }
    }

    pub fn publish(
        &self,
        line: DeviceClockLine,
        source: CallbackClockSource,
        anchor_jitter_ns: f64,
    ) {
        let seq = self.seq.fetch_add(1, Ordering::Relaxed);
        fence(Ordering::Release);
        self.source.store(source as u8, Ordering::Relaxed);
        self.frame.store(line.frame, Ordering::Relaxed);
        self.nanos.store(line.nanos.max(1), Ordering::Relaxed);
        self.frames_per_ns_bits
            .store(line.frames_per_ns.to_bits(), Ordering::Relaxed);
        self.anchor_jitter_ns_bits
            .store(anchor_jitter_ns.to_bits(), Ordering::Relaxed);
        self.seq.store(seq.wrapping_add(2), Ordering::Release);
    }

    /// The source, the line if one has been published, and the anchor jitter.
    #[must_use]
    pub fn load(&self) -> (CallbackClockSource, Option<DeviceClockLine>, f64) {
        loop {
            let seq = self.seq.load(Ordering::Acquire);
            if seq & 1 != 0 {
                std::hint::spin_loop();
                continue;
            }
            let source = CallbackClockSource::from_bits(self.source.load(Ordering::Relaxed));
            let nanos = self.nanos.load(Ordering::Relaxed);
            let line = DeviceClockLine {
                frame: self.frame.load(Ordering::Relaxed),
                nanos,
                frames_per_ns: f64::from_bits(self.frames_per_ns_bits.load(Ordering::Relaxed)),
            };
            let anchor_jitter_ns =
                f64::from_bits(self.anchor_jitter_ns_bits.load(Ordering::Relaxed));
            fence(Ordering::Acquire);
            if self.seq.load(Ordering::Relaxed) == seq {
                return (source, (nanos != 0).then_some(line), anchor_jitter_ns);
            }
        }
    }
}

static DEVICE_CLOCK: DeviceClockCell = DeviceClockCell::new();

/// Publishes the line fitted by the active render callback.
#[inline(always)]
pub fn publish_device_clock(
    line: DeviceClockLine,
    source: CallbackClockSource,
    anchor_jitter_ns: f64,
) {
    DEVICE_CLOCK.publish(line, source, anchor_jitter_ns);
}

/// Reads the published device clock and samples the host clock it uses.
///
/// `host_nanos_now` reads the host clock named by the source; when it cannot,
/// the line's own time is used.
pub fn load_device_clock_now<F>(
    mut host_nanos_now: F,
) -> (Instant, u64, CallbackClockSource, DeviceClockSnapshot)
where
    F: FnMut(Instant, CallbackClockSource) -> Option<u64>,
{
    let (source, line, anchor_jitter_ns) = DEVICE_CLOCK.load();
    let valid_at = Instant::now();
    let at_nanos =
        host_nanos_now(valid_at, source).unwrap_or_else(|| line.map_or(0, |line| line.nanos));
    let snapshot = DeviceClockSnapshot {
        line,
        total_frames: music_total_frames(),
        anchor_jitter_ns,
    };
    (valid_at, at_nanos, source, snapshot)
}

#[cfg(test)]
mod tests {
    use super::{
        DeviceClockCell, DeviceClockFit, DeviceClockLine, DeviceClockSnapshot, FIT_CAPACITY,
        FIT_SPAN_NS, MIN_SLOPE_ANCHORS, RESTART_MISSES,
    };
    use crate::CallbackClockSource;
    use std::sync::atomic::{AtomicBool, Ordering};

    const RATE: u32 = 48_000;
    const PERIOD: u64 = 128;
    const ORIGIN_NS: u64 = 5_000_000_000_000;
    const SOURCE: CallbackClockSource = CallbackClockSource::Instant;
    /// Callbacks after which a fit has a measured rate and a settled offset.
    const SETTLED: u64 = 512;

    /// Host time at which `frame` is heard on a device running `ppm` fast.
    fn true_nanos(frame: u64, ppm: f64) -> f64 {
        ORIGIN_NS as f64 + frame as f64 * 1e9 / (f64::from(RATE) * (1.0 + ppm * 1e-6))
    }

    /// Error of `line` against the true device clock at `frame`, in nanoseconds.
    fn line_error_ns(line: DeviceClockLine, frame: u64, ppm: f64, bias_ns: f64) -> f64 {
        let at = (true_nanos(frame, ppm) + bias_ns).round() as u64;
        (line.frame_at(at) - frame as f64) * 1e9 / f64::from(RATE)
    }

    /// Deterministic wake-up delays, uniform in `0..max_ns`.
    fn jitter(state: &mut u64, max_ns: u64) -> u64 {
        *state = state
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        (*state >> 33) % max_ns
    }

    #[test]
    fn exact_anchors_reproduce_the_device_clock() {
        let mut fit = DeviceClockFit::new(RATE);
        for k in 0..2_000 {
            let frame = k * PERIOD;
            let line = fit
                .observe(frame, true_nanos(frame, 0.0).round() as u64, SOURCE)
                .unwrap();
            for ahead in [0, PERIOD / 2, PERIOD * 3] {
                let error = line_error_ns(line, frame + ahead, 0.0, 0.0);
                assert!(error.abs() < 1.0, "callback {k}: {error} ns");
            }
        }
    }

    #[test]
    fn fitted_rate_tracks_device_drift() {
        for ppm in [-120.0, 37.0, 250.0] {
            let mut fit = DeviceClockFit::new(RATE);
            let mut line = None;
            for k in 0..SETTLED * 2 {
                let frame = k * PERIOD;
                line = fit.observe(frame, true_nanos(frame, ppm).round() as u64, SOURCE);
            }
            let line = line.unwrap();
            let fitted_ppm = (line.frames_per_ns * 1e9 / f64::from(RATE) - 1.0) * 1e6;
            assert!(
                (fitted_ppm - ppm).abs() < 0.05,
                "fitted {fitted_ppm} ppm for {ppm}"
            );
            let newest = (SETTLED * 2 - 1) * PERIOD;
            for ahead in [0, PERIOD, 10 * PERIOD] {
                let error = line_error_ns(line, newest + ahead, ppm, 0.0);
                assert!(
                    error.abs() < 2.0,
                    "{ppm} ppm, {ahead} frames ahead: {error} ns"
                );
            }
        }
    }

    #[test]
    fn wake_up_jitter_averages_out() {
        // Anchors arrive up to 1 ms late, like callbacks that read the host clock
        // after waking. The fit settles on the mean delay with little spread.
        let mut fit = DeviceClockFit::new(RATE);
        let mut state = 17;
        let mut errors = Vec::new();
        for k in 0..6_000u64 {
            let frame = k * PERIOD;
            let anchor = true_nanos(frame, 80.0).round() as u64 + jitter(&mut state, 1_000_000);
            let line = fit.observe(frame, anchor, SOURCE).unwrap();
            if k >= SETTLED {
                errors.push(line_error_ns(line, frame, 80.0, 500_000.0));
            }
        }
        let rms = (errors.iter().map(|e| e * e).sum::<f64>() / errors.len() as f64).sqrt();
        let max = errors.iter().fold(0.0f64, |m, e| m.max(e.abs()));
        assert!(rms < 40_000.0, "rms {rms} ns");
        assert!(max < 140_000.0, "max {max} ns");
    }

    #[test]
    fn a_full_window_averages_jitter_to_microseconds() {
        // With 16 s of 2.7 ms anchors, uniform 0-1 ms delays (289 us standard
        // deviation) leave about 2 * 289 / sqrt(6000) = 7.5 us at the newest frame.
        // Consecutive errors are correlated, so sample independent runs.
        let finals: Vec<f64> = (1..=8u64)
            .map(|seed| {
                let mut fit = DeviceClockFit::new(RATE);
                let mut state = seed * 7_919;
                let mut line = None;
                let mut frame = 0;
                for _ in 0..6_000 {
                    let anchor =
                        true_nanos(frame, 80.0).round() as u64 + jitter(&mut state, 1_000_000);
                    line = fit.observe(frame, anchor, SOURCE).or(line);
                    frame += PERIOD;
                }
                line_error_ns(line.unwrap(), frame - PERIOD, 80.0, 500_000.0)
            })
            .collect();
        let rms = (finals.iter().map(|e| e * e).sum::<f64>() / finals.len() as f64).sqrt();
        assert!(rms < 15_000.0, "rms {rms} ns over {finals:?}");
    }

    #[test]
    fn old_anchors_leave_the_fit() {
        // The device rate steps from nominal to +200 ppm 20 s in. Anchors older
        // than the 16 s span leave the fit, so it ends on the new rate exactly.
        let switch_frame = 20 * u64::from(RATE);
        let switch_ns = true_nanos(switch_frame, 0.0);
        let nanos_at = |frame: u64| {
            if frame <= switch_frame {
                true_nanos(frame, 0.0)
            } else {
                switch_ns + (frame - switch_frame) as f64 * 1e9 / (f64::from(RATE) * 1.000_2)
            }
        };
        let mut fit = DeviceClockFit::new(RATE);
        let mut line = None;
        let mut frame = 0;
        while frame < switch_frame + 18 * u64::from(RATE) {
            line = fit.observe(frame, nanos_at(frame).round() as u64, SOURCE);
            frame += PERIOD;
        }
        let line = line.unwrap();
        let fitted_ppm = (line.frames_per_ns * 1e9 / f64::from(RATE) - 1.0) * 1e6;
        assert!((fitted_ppm - 200.0).abs() < 0.05, "fitted {fitted_ppm} ppm");
        let span_ns = fit.newest.1 - fit.anchors[fit.head].1;
        assert!(
            span_ns <= FIT_SPAN_NS && fit.len < FIT_CAPACITY,
            "{span_ns} ns, {} anchors",
            fit.len
        );
    }

    #[test]
    fn running_sums_match_a_direct_fit() {
        let mut fit = DeviceClockFit::new(RATE);
        let mut state = 3;
        for k in 0..9_000u64 {
            let frame = k * PERIOD + k % 7;
            let anchor = true_nanos(frame, -35.0).round() as u64 + jitter(&mut state, 400_000);
            let line = fit.observe(frame, anchor, SOURCE).unwrap();
            if k % 1_000 != 999 {
                continue;
            }
            // Two-pass least squares over exactly the anchors in the window.
            let anchors: Vec<(f64, f64)> = (0..fit.len)
                .map(|i| fit.anchors[(fit.head + i) % FIT_CAPACITY])
                .map(|(f, n)| (f as f64 - frame as f64, n as f64 - anchor as f64))
                .collect();
            let count = anchors.len() as f64;
            let mean_x = anchors.iter().map(|a| a.0).sum::<f64>() / count;
            let mean_y = anchors.iter().map(|a| a.1).sum::<f64>() / count;
            let var: f64 = anchors.iter().map(|a| (a.0 - mean_x).powi(2)).sum();
            let cov: f64 = anchors
                .iter()
                .map(|a| (a.0 - mean_x) * (a.1 - mean_y))
                .sum();
            let slope = cov / var;
            let direct_nanos = anchor as f64 + mean_y - slope * mean_x;
            assert!(
                (line.nanos as f64 - direct_nanos).abs() <= 1.0,
                "callback {k}"
            );
            assert!(
                (line.frames_per_ns.recip() / slope - 1.0).abs() < 1e-9,
                "callback {k}"
            );
        }
    }

    #[test]
    fn rebasing_keeps_the_line() {
        // 8,000 callbacks span 21 s, so the oldest anchor has moved past the origin.
        let mut fit = DeviceClockFit::new(RATE);
        let mut state = 8;
        for k in 0..8_000u64 {
            let frame = k * PERIOD;
            let anchor = true_nanos(frame, 12.0).round() as u64 + jitter(&mut state, 200_000);
            fit.observe(frame, anchor, SOURCE);
        }
        let before = fit.fit();
        let origin = fit.origin;
        fit.rebase();
        assert_ne!(fit.origin, origin);
        let after = fit.fit();
        assert_eq!(after.frame, before.frame);
        assert!(after.nanos.abs_diff(before.nanos) <= 1);
        assert!((after.frames_per_ns / before.frames_per_ns - 1.0).abs() < 1e-12);
    }

    #[test]
    fn warm_up_uses_the_nominal_rate() {
        let mut fit = DeviceClockFit::new(RATE);
        let mut state = 5;
        for k in 0..(MIN_SLOPE_ANCHORS as u64 - 1) {
            let frame = k * PERIOD;
            let anchor = true_nanos(frame, 0.0).round() as u64 + jitter(&mut state, 1_000_000);
            let line = fit.observe(frame, anchor, SOURCE).unwrap();
            assert_eq!(line.frames_per_ns, f64::from(RATE) / 1e9);
        }
    }

    #[test]
    fn isolated_misses_are_left_out() {
        let mut fit = DeviceClockFit::new(RATE);
        for k in 0..200 {
            let frame = k * PERIOD;
            fit.observe(frame, true_nanos(frame, 0.0).round() as u64, SOURCE);
        }
        let before = fit.line().unwrap();
        for k in 200..400 {
            let frame = k * PERIOD;
            let spike = if k % 50 == 0 { 3_000_000 } else { 0 };
            let observed =
                fit.observe(frame, true_nanos(frame, 0.0).round() as u64 + spike, SOURCE);
            assert_eq!(observed.is_none(), spike != 0, "callback {k}");
        }
        let after = fit.line().unwrap();
        assert!(line_error_ns(after, 399 * PERIOD, 0.0, 0.0).abs() < 1.0);
        assert!((after.frame_at(before.nanos) - before.frame as f64).abs() < 1e-3);
    }

    #[test]
    fn a_moved_timeline_restarts_the_fit() {
        // An underrun delays every later frame by 20 ms.
        let mut fit = DeviceClockFit::new(RATE);
        for k in 0..600 {
            let frame = k * PERIOD;
            fit.observe(frame, true_nanos(frame, 0.0).round() as u64, SOURCE);
        }
        for k in 600..610u64 {
            let frame = k * PERIOD;
            let observed = fit.observe(
                frame,
                true_nanos(frame, 0.0).round() as u64 + 20_000_000,
                SOURCE,
            );
            let accepted = k - 600 >= u64::from(RESTART_MISSES) - 1;
            assert_eq!(observed.is_some(), accepted, "callback {k}");
            if let Some(line) = observed {
                assert!(line_error_ns(line, frame, 0.0, 20_000_000.0).abs() < 1.0);
            }
        }
    }

    #[test]
    fn zero_anchors_and_clock_changes() {
        let mut fit = DeviceClockFit::new(RATE);
        assert_eq!(fit.observe(0, 0, SOURCE), None);
        assert_eq!(fit.line(), None);
        for k in 0..100 {
            let frame = k * PERIOD;
            fit.observe(frame, true_nanos(frame, 0.0).round() as u64, SOURCE);
        }
        assert_eq!(fit.observe(100 * PERIOD, 0, SOURCE), None);
        assert!(fit.line().is_some());
        #[cfg(windows)]
        {
            // Another host clock starts a new fit rather than mixing domains.
            let line = fit
                .observe(101 * PERIOD, 7, CallbackClockSource::Qpc)
                .unwrap();
            assert_eq!((line.frame, line.nanos), (101 * PERIOD, 7));
        }
        fit.restart();
        assert_eq!(fit.line(), None);
    }

    #[test]
    fn snapshot_stays_within_rendered_audio_and_track() {
        let line = DeviceClockLine {
            frame: 48_000,
            nanos: 2_000_000_000,
            frames_per_ns: f64::from(RATE) / 1e9,
        };
        let snapshot = DeviceClockSnapshot {
            line: Some(line),
            total_frames: 48_128,
            anchor_jitter_ns: 0.0,
        };
        assert_eq!(snapshot.track_frames_at(0, 2_000_000_000), 48_000.0);
        assert_eq!(snapshot.track_frames_at(24_000, 2_001_000_000), 24_048.0);
        // A stalled callback cannot advance past the audio it rendered.
        assert_eq!(snapshot.track_frames_at(0, 3_000_000_000), 48_128.0);
        // Before the track starts, its position is zero.
        assert_eq!(snapshot.track_frames_at(60_000, 2_000_000_000), 0.0);
        let empty = DeviceClockSnapshot {
            line: None,
            total_frames: 512,
            anchor_jitter_ns: 0.0,
        };
        assert_eq!(empty.track_frames_at(256, 123), 256.0);
    }

    #[test]
    fn anchor_jitter_reports_the_backend_noise() {
        let mut fit = DeviceClockFit::new(RATE);
        for k in 0..2_000u64 {
            let frame = k * PERIOD;
            fit.observe(frame, true_nanos(frame, 0.0).round() as u64, SOURCE);
        }
        assert!(
            fit.anchor_jitter_ns() < 1.0,
            "{} ns",
            fit.anchor_jitter_ns()
        );
        // Uniform delays over 1 ms have a standard deviation of 289 us.
        let mut fit = DeviceClockFit::new(RATE);
        let mut state = 99;
        for k in 0..4_000u64 {
            let frame = k * PERIOD;
            let anchor = true_nanos(frame, 0.0).round() as u64 + jitter(&mut state, 1_000_000);
            fit.observe(frame, anchor, SOURCE);
        }
        let jitter_us = fit.anchor_jitter_ns() / 1_000.0;
        assert!((230.0..350.0).contains(&jitter_us), "{jitter_us} us");
        fit.restart();
        assert_eq!(fit.anchor_jitter_ns(), 0.0);
    }

    #[test]
    fn readers_never_see_a_torn_line() {
        let cell = DeviceClockCell::new();
        assert_eq!(cell.load().1, None);
        let done = AtomicBool::new(false);
        std::thread::scope(|scope| {
            scope.spawn(|| {
                for k in 1..200_000u64 {
                    cell.publish(
                        DeviceClockLine {
                            frame: k,
                            nanos: k * 1_000,
                            frames_per_ns: k as f64,
                        },
                        SOURCE,
                        k as f64 * 0.5,
                    );
                }
                done.store(true, Ordering::Release);
            });
            while !done.load(Ordering::Acquire) {
                if let (_, Some(line), jitter) = cell.load() {
                    assert_eq!(line.nanos, line.frame * 1_000);
                    assert_eq!(line.frames_per_ns, line.frame as f64);
                    assert_eq!(jitter, line.frame as f64 * 0.5);
                }
            }
        });
        assert_eq!(cell.load().1.unwrap().frame, 199_999);
    }
}
