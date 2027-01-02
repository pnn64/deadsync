//! Experimental note travel for uncapped Vulkan Mailbox. On Windows DWM,
//! pipeline age is estimated from frame gaps calibrated at 323-410 FPS on a
//! 240 Hz desktop. When the platform supplies directly measured sample-to-
//! scanout latency (such as Wayland `wp_presentation`), the phase center and
//! latency drift are tracked from those observations instead.

use super::{SongTimeNs, song_time_ns_invalid};

/// Display signal in the same monotonic host timebase as the audio snapshot.
#[derive(Clone, Copy, Debug)]
pub struct NoteScrollRefresh {
    pub sampled_ns: u64,
    pub vblank_ns: u64,
    pub period_ns: u64,
    /// Directly measured monotonic duration from frame sample/arming to display
    /// scanout when available (e.g., Wayland `wp_presentation`). `None` uses
    /// the DWM frame-gap heuristic.
    pub measured_latency_ns: Option<u64>,
}

impl NoteScrollRefresh {
    fn valid(self, now: u64) -> bool {
        (1_000_000..=40_000_000).contains(&self.period_ns)
            && self.sampled_ns != 0
            && self.sampled_ns <= now
            && now - self.sampled_ns <= 100_000_000
            && self.vblank_ns != 0
            && self.vblank_ns.abs_diff(now) < 250_000_000
    }
}

const WINDOW: usize = 32;
const LATENCY_WINDOW: usize = 16;
const MIN_LATENCY_SAMPLES: usize = 8;
const MEASURED_SPREAD_RANK: usize = WINDOW - 5; // 87.5th percentile (drops up to 4 blips)
const MEASURED_STALL_WINDOW: usize = 4;
const MIN_MEASURED_LATENCY_NS: u64 = 100_000;
const MAX_MEASURED_LATENCY_NS: u64 = 100_000_000;
const MAX_OFFSET_NS: f64 = 5_000_000.0;

#[derive(Default)]
struct History {
    period: u64,
    gaps: [u64; WINDOW],
    next: usize,
    latencies: [u64; LATENCY_WINDOW],
    latency_count: usize,
    latency_next: usize,
    last_vblank_ns: u64,
    last_latency_ns: u64,
    baseline: Option<f64>,
    age_delta: f64,
}

impl History {
    fn record_measured_latency(&mut self, vblank_ns: u64, latency_ns: u64) {
        if vblank_ns == self.last_vblank_ns
            || !(MIN_MEASURED_LATENCY_NS..=MAX_MEASURED_LATENCY_NS).contains(&latency_ns)
        {
            return;
        }
        self.last_vblank_ns = vblank_ns;
        self.last_latency_ns = latency_ns;
        self.latencies[self.latency_next] = latency_ns;
        self.latency_next = (self.latency_next + 1) % LATENCY_WINDOW;
        if self.latency_count < LATENCY_WINDOW {
            self.latency_count += 1;
        }
    }

    fn measured_lead_and_span(&self) -> Option<(f64, f64)> {
        if self.latency_count < MIN_LATENCY_SAMPLES {
            return None;
        }
        let mut sorted = [0u64; LATENCY_WINDOW];
        let count = self.latency_count;
        sorted[..count].copy_from_slice(&self.latencies[..count]);
        sorted[..count].sort_unstable();
        let trim = (count / 8).max(1);
        let low = sorted[trim] as f64;
        let high = sorted[count - 1 - trim] as f64;
        let lead = 0.5 * (low + high);
        let span = (sorted[count - 1] - sorted[0]) as f64;
        Some((lead, span))
    }

    fn observe(&mut self, elapsed: u64, sample: NoteScrollRefresh, now: u64) -> f64 {
        if self.period.abs_diff(sample.period_ns) > sample.period_ns / 50 {
            *self = Self {
                period: sample.period_ns,
                ..Self::default()
            };
        }
        let period = sample.period_ns as f64;
        self.gaps[self.next] = elapsed;
        self.next = (self.next + 1) % WINDOW;
        if let Some(latency_ns) = sample.measured_latency_ns {
            self.record_measured_latency(sample.vblank_ns, latency_ns);
        } else {
            self.latency_count = 0;
            self.latency_next = 0;
            self.last_vblank_ns = 0;
            self.last_latency_ns = 0;
        }
        if self.gaps[WINDOW - 1] == 0 {
            return 0.0;
        }

        let mean = self.gaps.iter().sum::<u64>() as f64 / WINDOW as f64;
        let mut dt = elapsed.min(10_000_000) as f64;
        let (predicted, lead, latency_span) = if sample.measured_latency_ns.is_some() {
            // Do not apply the Windows DWM heuristic before enough direct
            // presentations have established this compositor's pipeline age.
            let Some((measured_lead, span)) = self.measured_lead_and_span() else {
                return 0.0;
            };
            (measured_lead, measured_lead, Some(span))
        } else {
            // Estimate the change in image age relative to this song's first
            // full window. One slow frame must not recalibrate the player's offset.
            let estimate = |gap: f64| 1.5 * gap.min(0.875 * period);
            let capped =
                self.gaps.iter().map(|&g| g.min(6_000_000)).sum::<u64>() as f64 / WINDOW as f64;
            let mut predicted = estimate(capped);
            let baseline = *self.baseline.get_or_insert(predicted);
            let center = baseline + self.age_delta;
            let recent: [u64; 4] = std::array::from_fn(|i| {
                self.gaps[(self.next + WINDOW - 1 - i) % WINDOW].min(6_000_000)
            });
            let low = *recent.iter().min().unwrap();
            let high = *recent.iter().max().unwrap();
            // Settle faster only after four similar gaps consistently on the
            // same side of the current estimate.
            if high - low <= 500_000
                && (estimate(low as f64) - center > 800_000.0
                    || center - estimate(high as f64) > 800_000.0)
            {
                predicted = estimate(recent.iter().sum::<u64>() as f64 / 4.0);
                dt *= 6.0;
            }
            (predicted, 1.5 * mean - 450_000.0, None)
        };
        let baseline = *self.baseline.get_or_insert(predicted);
        let bound = (1.25 * period).min(MAX_OFFSET_NS);
        let target = (predicted - baseline).clamp(-bound, bound);
        let delta = (target - self.age_delta) * (dt / 50_000_000.0).min(1.0);
        self.age_delta += delta.clamp(-0.02 * dt, 0.02 * dt);

        let until_vblank = sample.vblank_ns as i128 - now as i128;
        let phase = self.phase(period, until_vblank as f64, mean, lead, latency_span);
        (self.age_delta + phase).clamp(-MAX_OFFSET_NS, MAX_OFFSET_NS)
    }

    fn phase(
        &self,
        period: f64,
        until_vblank: f64,
        mean: f64,
        lead: f64,
        latency_span: Option<f64>,
    ) -> f64 {
        // Fade out near the refresh rate, above twice refresh, and when
        // frame times are too irregular to predict the next visible image.
        let ratio = mean / period;
        if !(0.5..0.98).contains(&ratio) {
            return 0.0;
        }
        let mut weight = ((ratio - 0.50) / 0.03)
            .min((0.98 - ratio) / 0.13)
            .clamp(0.0, 1.0);
        if let Some(span) = latency_span {
            // When direct presentation latency is available, isolated Wayland
            // acquire blips (~0.5 ms) should not disable phase for all 32
            // frames (~90 ms). Gate sustained irregularity via the 87.5th
            // percentile deviation and gate real stalls over the last 4 frames.
            let mut devs = self.gaps.map(|g| (g as f64 - mean).abs());
            let (_, nth, _) = devs.select_nth_unstable_by(MEASURED_SPREAD_RANK, f64::total_cmp);
            let sustained_weight = (2.0 - 10.0 * (*nth) / period).clamp(0.0, 1.0);
            let mut recent_dev = 0.0f64;
            for k in 0..MEASURED_STALL_WINDOW {
                let g = self.gaps[(self.next + WINDOW - 1 - k) % WINDOW] as f64;
                recent_dev = recent_dev.max((g - mean).abs());
            }
            let stall_weight = ((0.30 - recent_dev / period) / 0.12).clamp(0.0, 1.0);
            // In steady state, shown-image ages stay strictly inside one
            // refresh interval around `lead`. Fade out when the window span
            // or the newest observation approaches the +/-0.5*period branch cut.
            let span_ratio = span / period;
            let span_weight = ((0.92 - span_ratio) / 0.14).clamp(0.0, 1.0);
            let latest_dev = (self.last_latency_ns as f64 - lead).abs() / period;
            let dev_weight = ((0.45 - latest_dev) / 0.09).clamp(0.0, 1.0);
            weight *= sustained_weight * stall_weight * span_weight * dev_weight;
        } else {
            let spread = self
                .gaps
                .iter()
                .map(|&g| (g as f64 - mean).abs())
                .fold(0.0, f64::max);
            weight *= (2.0 - 10.0 * spread / period).clamp(0.0, 1.0);
        }
        let residual = until_vblank - lead;
        let phase = residual - period * (residual / period).round_ties_even();
        // Both sides meet at zero where the nearest refresh changes.
        let amount = (0.95 * phase.abs())
            .min(period - 2.0 * phase.abs())
            .min(1_000_000.0);
        weight * amount.copysign(phase)
    }
}

#[derive(Default)]
pub(super) struct Clock {
    pub(super) sample: Option<NoteScrollRefresh>,
    history: History,
    previous: Option<(u64, SongTimeNs, f32)>,
    applied: SongTimeNs,
}

impl Clock {
    pub(super) fn advance(&mut self, host: u64, raw: SongTimeNs, rate: f32) -> SongTimeNs {
        let sample = self.sample.filter(|s| s.valid(host));
        if host == 0
            || song_time_ns_invalid(raw)
            || !rate.is_finite()
            || rate <= 0.0
            || rate > 100.0
            || (sample.is_none() && self.applied == 0)
        {
            *self = Self::default();
            return raw;
        }
        let Some((last_host, last_raw, last_rate)) = self.previous else {
            self.previous = Some((host, raw, rate));
            return raw;
        };
        let elapsed = host.saturating_sub(last_host);
        let step = raw.saturating_sub(last_raw);
        let speed = f64::from(rate);
        // Hold the last position over a small audio correction. Keep the
        // high-water mark so repeated corrections cannot accumulate drift.
        if host >= last_host
            && elapsed < 50_000_000
            && rate == last_rate
            && step <= 0
            && step as f64 >= -MAX_OFFSET_NS * speed
        {
            return last_raw.saturating_add(self.applied);
        }
        self.previous = Some((host, raw, rate));
        if elapsed == 0
            || elapsed >= 50_000_000
            || rate != last_rate
            || step <= 0
            || (step as f64 - elapsed as f64 * speed).abs() > 10_000_000.0 * speed
        {
            self.history = History::default();
            self.applied = 0;
            return raw;
        }
        let target = if let Some(sample) = sample {
            self.history.observe(elapsed, sample, host)
        } else {
            self.history = History::default();
            0.0
        };
        // Estimates are wall time. Scale once into song time, and spend at
        // most half the frame's progress on a correction, including fade-out.
        let limit = (step.min((elapsed as f64 * speed) as i64)) / 2;
        let wanted = (target * speed).round_ties_even() as i64;
        self.applied = wanted.clamp(self.applied - limit, self.applied + limit);
        raw.saturating_add(self.applied)
    }
}

#[cfg(test)]
#[path = "refresh_scroll_tests.rs"]
mod tests;
