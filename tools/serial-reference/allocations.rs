//! Single-threaded Rust heap accounting. Kept out of the cycles build.
use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;
use std::hint::black_box;

#[derive(Default, Clone, Copy)]
struct Totals {
    calls: usize,
    bytes: usize,
    reallocs: usize,
    growth: usize,
    live: isize,
    peak: isize,
}

thread_local! {
    static COUNT: Cell<Option<Totals>> = const { Cell::new(None) };
}

fn record(old: Option<usize>, new: usize) {
    // No heap work or locks inside the allocator.
    let _ = COUNT.try_with(|cell| {
        if let Some(mut t) = cell.get() {
            if let Some(old) = old {
                if new != 0 {
                    t.reallocs += 1;
                    t.growth += new.saturating_sub(old);
                }
                t.live -= old as isize;
            } else {
                t.calls += 1;
                t.bytes += new;
            }
            t.live += new as isize;
            t.peak = t.peak.max(t.live);
            cell.set(Some(t));
        }
    });
}

struct Counter;
#[global_allocator]
static HEAP: Counter = Counter;

// SAFETY: all allocation operations forward the original layout, pointer
// and size to System. Failed requests leave the original block untouched.
unsafe impl GlobalAlloc for Counter {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        let p = unsafe { System.alloc(layout) };
        if !p.is_null() {
            record(None, layout.size());
        }
        p
    }
    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        let p = unsafe { System.alloc_zeroed(layout) };
        if !p.is_null() {
            record(None, layout.size());
        }
        p
    }
    unsafe fn dealloc(&self, p: *mut u8, layout: Layout) {
        record(Some(layout.size()), 0);
        unsafe { System.dealloc(p, layout) }
    }
    unsafe fn realloc(&self, p: *mut u8, layout: Layout, size: usize) -> *mut u8 {
        let q = unsafe { System.realloc(p, layout, size) };
        if !q.is_null() {
            record(Some(layout.size()), size);
        }
        q
    }
}

pub fn compare(label: &str, n: usize, mut old: impl FnMut(), mut new: impl FnMut()) {
    for (name, f) in [("old", &mut old as &mut dyn FnMut()), ("new", &mut new)] {
        for _ in 0..3 {
            f();
        }
        measure(label, name, n.min(1000), f);
    }
}

/// Measure without warming up, e.g. for the first use of thread-local buffers.
pub fn measure(label: &str, name: &str, n: usize, f: &mut dyn FnMut()) {
    COUNT.set(Some(Totals::default()));
    for _ in 0..n {
        black_box(&mut *f)();
    }
    let t = COUNT.replace(None).unwrap();
    println!(
        "{label},{name},{n},{},{},{},{},{},{}",
        t.calls, t.bytes, t.reallocs, t.growth, t.live, t.peak
    );
}
