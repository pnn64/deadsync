use std::hint::black_box;

#[derive(Default)]
#[repr(C)]
struct Counts {
    calls: u64,
    bytes: u64,
    reallocs: u64,
    growth: u64,
}

unsafe extern "C" {
    fn window_count(out: *mut Counts);
}

pub fn compare(label: &str, n: usize, mut old: impl FnMut(), mut new: impl FnMut()) {
    for (name, f) in [("old", &mut old as &mut dyn FnMut()), ("new", &mut new)] {
        for _ in 0..3 {
            f();
        }
        let n = n.min(1000);
        let mut totals = Counts::default();
        // SAFETY: this thread alone uses the stack record. The probe is
        // detached before reading totals and the benchmark aborts on panic.
        unsafe { window_count(&raw mut totals) };
        for _ in 0..n {
            black_box(&mut *f)();
        }
        unsafe { window_count(std::ptr::null_mut()) };
        println!(
            "{label},{name},{n},{},{},{},{}",
            totals.calls, totals.bytes, totals.reallocs, totals.growth
        );
    }
}
