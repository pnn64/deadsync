//! Isolate host wait costs from windowing and GPU/WSI driver activity.
use deadlib_render_backend_gl_preview::{
    cadence::Cadence,
    waiter::{FrameWaiter, WaitMode},
};
use std::time::{Duration, Instant};
#[cfg(windows)]
fn thread_cpu_ns() -> (u64, u64) {
    use std::ffi::c_void;
    #[repr(C)]
    #[derive(Default)]
    struct FileTime {
        low: u32,
        high: u32,
    }
    impl FileTime {
        fn ns(self) -> u64 {
            ((self.high as u64) << 32 | self.low as u64) * 100
        }
    }
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetCurrentThread() -> *mut c_void;
        fn GetThreadTimes(
            thread: *mut c_void,
            creation: *mut FileTime,
            exit: *mut FileTime,
            kernel: *mut FileTime,
            user: *mut FileTime,
        ) -> i32;
    }
    let (mut c, mut e, mut k, mut u) = (
        FileTime::default(),
        FileTime::default(),
        FileTime::default(),
        FileTime::default(),
    );
    assert_ne!(
        unsafe { GetThreadTimes(GetCurrentThread(), &mut c, &mut e, &mut k, &mut u) },
        0
    );
    (k.ns(), u.ns())
}
#[cfg(not(windows))]
fn thread_cpu_ns() -> (u64, u64) {
    (0, 0)
}
fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let get = |i, d| args.get(i).map_or(d, String::as_str);
    let mode = match get(0, "standard") {
        "standard" => WaitMode::Standard,
        "reusable" => WaitMode::Reusable,
        "spin" => WaitMode::Spin,
        _ => panic!("wait mode"),
    };
    let frames: usize = get(1, "4000").parse().unwrap();
    let fps: u64 = get(2, "1000").parse().unwrap();
    let spin = Duration::from_micros(get(3, "0").parse().unwrap());
    assert!(frames > 0);
    let mut waiter = FrameWaiter::new(mode);
    let mut samples = Vec::with_capacity(frames);
    let mut missed = 0;
    let epoch = Instant::now();
    let mut cadence = Cadence::new(epoch, fps * 1000).unwrap();
    let before = thread_cpu_ns();
    for _ in 0..frames {
        let d = cadence.next(Instant::now());
        missed += d.missed_ticks;
        samples.push(waiter.wait(d.target, spin).as_nanos() as u64);
    }
    let elapsed = epoch.elapsed();
    let after = thread_cpu_ns();
    samples.sort_unstable();
    let p = |q: usize| samples[(samples.len() * q).div_ceil(1000) - 1] as f64 / 1000.;
    println!(
        "mode={:?} frames={frames} fps={fps} missed={missed} failures={} elapsed_ms={:.3} thread_kernel_ms={:.3} thread_user_ms={:.3} lateness_us p50={:.3} p99={:.3} p99.9={:.3} max={:.3}",
        waiter.mode(),
        waiter.failures(),
        elapsed.as_secs_f64() * 1000.,
        after.0.saturating_sub(before.0) as f64 / 1e6,
        after.1.saturating_sub(before.1) as f64 / 1e6,
        p(500),
        p(990),
        p(999),
        p(1000)
    );
}
