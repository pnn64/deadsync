//! Optional diagnostic collection for the two external A/B hosts.
use deadlib_render_backend_metal_preview::{
    AcquireMode, AcquireStats, DeferredReason, FrameReport, PresentationStats, PresentedSample,
};
use std::time::Duration;
pub fn acquire_mode() -> AcquireMode {
    match std::env::var("DEADLIB_METAL_ACQUIRE").as_deref() {
        Ok("direct") | Err(_) => AcquireMode::Direct,
        Ok("demand") => AcquireMode::Demand,
        _ => panic!("DEADLIB_METAL_ACQUIRE=direct|demand"),
    }
}
pub fn feedback() -> bool {
    std::env::var_os("DEADLIB_METAL_PRESENT_FEEDBACK").is_some()
}
pub fn drawable_count() -> usize {
    std::env::var("DEADLIB_METAL_DRAWABLES")
        .ok()
        .map_or(3, |s| s.parse().unwrap())
}
const CAP: usize = 32768;
pub struct Trace {
    enabled: bool,
    deferred: [u64; 4],
    worker: Vec<u64>,
    held: Vec<u64>,
    samples: Vec<PresentedSample>,
}
impl Trace {
    pub fn new() -> Self {
        let enabled = feedback();
        let cap = if enabled { CAP } else { 0 };
        Self {
            enabled,
            deferred: [0; 4],
            worker: Vec::with_capacity(cap),
            held: Vec::with_capacity(cap),
            samples: Vec::with_capacity(cap),
        }
    }
    pub fn submitted(&mut self, r: FrameReport) {
        if self.enabled
            && self.worker.len() < CAP
            && let Some(n) = r.drawable_worker_ns
        {
            self.worker.push(n);
            self.held.push(r.drawable_held_ns);
        }
    }
    pub fn deferred(&mut self, r: DeferredReason) {
        self.deferred[match r {
            DeferredReason::Suspended => 0,
            DeferredReason::GpuBusy => 1,
            DeferredReason::DrawableUnavailable => 2,
            DeferredReason::DrawablePending => 3,
        }] += 1;
    }
    pub fn collect(
        &mut self,
        mut poll: impl FnMut(&mut [PresentedSample]) -> PresentationStats,
    ) -> PresentationStats {
        if !self.enabled {
            return PresentationStats::default();
        }
        let mut batch = [PresentedSample::default(); 64];
        loop {
            let report = poll(&mut batch);
            let n = report.drained.min(CAP - self.samples.len());
            self.samples.extend_from_slice(&batch[..n]);
            if report.drained < batch.len() {
                return report;
            }
        }
    }
    pub fn finish(
        &mut self,
        stats: AcquireStats,
        mut poll: impl FnMut(&mut [PresentedSample]) -> PresentationStats,
    ) {
        println!(
            "presentation worker={stats:?} deferred(suspended,gpu,unavailable,pending)={:?}",
            self.deferred
        );
        if !self.enabled {
            return;
        }
        // Let pending display callbacks drain outside the measured interval.
        std::thread::sleep(Duration::from_millis(100));
        let tally = self.collect(&mut poll);
        println!(
            "presentation feedback={tally:?} samples={}",
            self.samples.len()
        );
        self.samples.sort_unstable_by_key(|s| s.presented_host_ns);
        let mut latency = Vec::with_capacity(self.samples.len());
        let mut intervals = Vec::with_capacity(self.samples.len());
        let mut last = None;
        for s in &self.samples {
            if let Some(t) = s.presented_host_ns {
                if t >= s.registered_host_ns {
                    latency.push(t - s.registered_host_ns);
                }
                if let Some(p) = last {
                    intervals.push(t - p);
                }
                last = Some(t);
            }
        }
        fn report(name: &str, s: &mut [u64]) {
            if s.is_empty() {
                return;
            }
            s.sort_unstable();
            let p = |q: usize| s[(s.len() * q).div_ceil(1000) - 1] as f64 / 1000.;
            println!(
                "{name}_us count={} p50={:.2} p95={:.2} p99={:.2} p99.9={:.2} max={:.2}",
                s.len(),
                p(500),
                p(950),
                p(990),
                p(999),
                p(1000)
            );
        }
        report("worker_next_drawable", &mut self.worker);
        report("drawable_ready_hold", &mut self.held);
        report("present_registered_to_display", &mut latency);
        report("display_interval", &mut intervals);
    }
}
