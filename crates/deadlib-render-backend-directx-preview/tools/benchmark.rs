//! Developer-only measurements, shared by the demo and A/B host.
use std::{
    alloc::{GlobalAlloc, Layout, System},
    sync::atomic::{AtomicU64, Ordering::Relaxed},
    time::{Duration, Instant},
};
static ALLOCS: AtomicU64 = AtomicU64::new(0);
static REALLOCS: AtomicU64 = AtomicU64::new(0);
struct Alloc;
unsafe impl GlobalAlloc for Alloc {
    unsafe fn alloc(&self, l: Layout) -> *mut u8 {
        ALLOCS.fetch_add(1, Relaxed);
        unsafe { System.alloc(l) }
    }
    unsafe fn alloc_zeroed(&self, l: Layout) -> *mut u8 {
        ALLOCS.fetch_add(1, Relaxed);
        unsafe { System.alloc_zeroed(l) }
    }
    unsafe fn dealloc(&self, p: *mut u8, l: Layout) {
        unsafe { System.dealloc(p, l) }
    }
    unsafe fn realloc(&self, p: *mut u8, l: Layout, n: usize) -> *mut u8 {
        REALLOCS.fetch_add(1, Relaxed);
        unsafe { System.realloc(p, l, n) }
    }
}
#[global_allocator]
static ALLOC: Alloc = Alloc;
pub fn counts() -> (u64, u64) {
    (ALLOCS.load(Relaxed), REALLOCS.load(Relaxed))
}
pub fn ns(d: Duration) -> u64 {
    d.as_nanos().min(u64::MAX as u128) as u64
}
pub fn stats(name: &str, values: &mut [u64]) {
    if values.is_empty() {
        return;
    }
    values.sort_unstable();
    let p = |n: usize| values[(values.len() * n).div_ceil(1000) - 1] as f64 / 1000.;
    println!(
        "{name} us: p50={:.2} p95={:.2} p99={:.2} p99.9={:.2} max={:.2}",
        p(500),
        p(950),
        p(990),
        p(999),
        p(1000)
    );
}
#[derive(Clone, Copy, Default)]
pub struct Sample {
    pub accepted: bool,
    pub draw: u64,
    pub wait: u64,
    pub queue: u64,
    pub upload: u64,
    pub record: u64,
    pub present: u64,
    pub gpu: Option<u64>,
    pub reason: u8,
}
pub struct Metrics {
    pub samples: Vec<Sample>,
    pub intervals: Vec<u64>,
    pub wakes: Vec<u64>,
    pub received: usize,
    pub missed: u64,
    pub allocs: u64,
    pub reallocs: u64,
    pub reasons: [usize; 6],
    last: Option<Instant>,
}
impl Metrics {
    pub fn new(n: usize) -> Self {
        Self {
            samples: Vec::with_capacity(n),
            intervals: Vec::with_capacity(n),
            wakes: Vec::with_capacity(n),
            received: 0,
            missed: 0,
            allocs: 0,
            reallocs: 0,
            reasons: [0; 6],
            last: None,
        }
    }
    pub fn push(&mut self, s: Sample, now: Instant) {
        if s.accepted {
            self.received += 1;
            if let Some(t) = self.last {
                self.intervals.push(ns(now - t));
            }
            self.last = Some(now);
        } else {
            self.reasons[s.reason.min(5) as usize] += 1;
        }
        self.samples.push(s);
    }
    pub fn measure(&mut self, f: impl FnOnce() -> Sample) -> Sample {
        let before = counts();
        let s = f();
        let after = counts();
        self.allocs += after.0 - before.0;
        self.reallocs += after.1 - before.1;
        s
    }
    pub fn report(mut self, elapsed: Duration) {
        println!(
            "attempts={} accepted={} accepted/s={:.2} elapsed={:.3}s missed={} deferred={:?} rust_allocs={} rust_reallocs={}",
            self.samples.len(),
            self.received,
            self.received as f64 / elapsed.as_secs_f64(),
            elapsed.as_secs_f64(),
            self.missed,
            self.reasons,
            self.allocs,
            self.reallocs
        );
        macro_rules! stage {
            ($f:ident) => {{
                let mut v = self.samples.iter().map(|s| s.$f).collect::<Vec<_>>();
                stats(stringify!($f), &mut v);
            }};
        }
        stage!(draw);
        stage!(wait);
        stage!(queue);
        stage!(upload);
        stage!(record);
        stage!(present);
        let mut gpu = self
            .samples
            .iter()
            .filter_map(|s| s.gpu)
            .collect::<Vec<_>>();
        stats("retired GPU", &mut gpu);
        stats("accepted interval", &mut self.intervals);
        stats("wake lateness", &mut self.wakes);
    }
}
use deadlib_render_backend_directx_preview::{DeferredReason, FrameOutcome, FrameReport};
pub fn dx_sample(out: FrameOutcome, draw: u64) -> Sample {
    let (accepted, r, reason) = match out {
        FrameOutcome::Submitted(r) => (true, r, 0),
        FrameOutcome::Deferred { reason, report } => {
            let reason = match reason {
                DeferredReason::Suspended => 1,
                DeferredReason::GpuBusy => 2,
                DeferredReason::QueueBusy => 3,
                DeferredReason::PresentBusy => 4,
                DeferredReason::Occluded => 5,
            };
            (false, report, reason)
        }
    };
    let FrameReport {
        wait_ns,
        queue_wait_ns,
        upload_ns,
        record_ns,
        present_ns,
        retired_gpu_ns,
        ..
    } = r;
    Sample {
        accepted,
        draw,
        wait: wait_ns,
        queue: queue_wait_ns,
        upload: upload_ns,
        record: record_ns,
        present: present_ns,
        gpu: retired_gpu_ns,
        reason,
    }
}
