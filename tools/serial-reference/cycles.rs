//! Windows counts scheduled thread cycles. Linux measures hardware cycles
//! in user space only, so report elapsed time separately for blocking I/O.
use std::time::Instant;

#[cfg(windows)]
struct Cycles;
#[cfg(windows)]
impl Cycles {
    fn new() -> Self {
        Self
    }
    fn read(&self) -> u64 {
        #[link(name = "kernel32")]
        unsafe extern "system" {
            fn QueryThreadCycleTime(thread: *mut std::ffi::c_void, cycles: *mut u64) -> i32;
            fn GetCurrentThread() -> *mut std::ffi::c_void;
        }
        let mut count = 0;
        assert_ne!(
            unsafe { QueryThreadCycleTime(GetCurrentThread(), &mut count) },
            0
        );
        count
    }
}

#[cfg(all(
    target_os = "linux",
    any(target_arch = "x86_64", target_arch = "x86", target_arch = "aarch64")
))]
struct Cycles(std::fs::File);
#[cfg(all(
    target_os = "linux",
    any(target_arch = "x86_64", target_arch = "x86", target_arch = "aarch64")
))]
impl Cycles {
    fn new() -> Self {
        use std::{ffi::c_long, os::fd::FromRawFd};
        // Linux UAPI asm/unistd.h, per syscall ABI.
        #[cfg(target_arch = "x86_64")]
        const PERF_EVENT_OPEN: c_long = 298;
        #[cfg(target_arch = "x86")]
        const PERF_EVENT_OPEN: c_long = 336;
        #[cfg(target_arch = "aarch64")]
        const PERF_EVENT_OPEN: c_long = 241;
        unsafe extern "C" {
            fn syscall(n: c_long, ...) -> c_long;
        }
        // perf_event_attr v0, PERF_TYPE_HARDWARE / PERF_COUNT_HW_CPU_CYCLES,
        // exclude kernel and hypervisor. Attach to this thread on any CPU.
        let mut attr = [0u64; 8];
        attr[0] = 64u64 << 32;
        attr[5] = (1 << 5) | (1 << 6);
        let fd = unsafe {
            syscall(
                PERF_EVENT_OPEN,
                attr.as_ptr(),
                0 as c_long,
                -1 as c_long,
                -1 as c_long,
                0 as c_long,
            )
        };
        assert!(
            fd >= 0,
            "perf_event_open: {}",
            std::io::Error::last_os_error()
        );
        Self(unsafe { std::fs::File::from_raw_fd(fd as i32) })
    }
    fn read(&self) -> u64 {
        use std::io::Read;
        let mut buf = [0; 8];
        (&self.0).read_exact(&mut buf).unwrap();
        u64::from_ne_bytes(buf)
    }
}

fn batch(clock: &Cycles, n: usize, f: &mut impl FnMut()) -> (u64, u128) {
    let start = Instant::now();
    let before = clock.read();
    for _ in 0..n {
        f();
    }
    (clock.read() - before, start.elapsed().as_nanos())
}
pub fn compare(label: &str, n: usize, mut old: impl FnMut(), mut new: impl FnMut()) {
    let pairs = std::env::args().nth(1).unwrap().parse::<usize>().unwrap();
    let clock = Cycles::new();
    for _ in 0..n.min(128) {
        old();
        new();
    }
    for i in 0..pairs {
        let (a, b);
        if i % 2 == 0 {
            a = batch(&clock, n, &mut old);
            b = batch(&clock, n, &mut new);
        } else {
            b = batch(&clock, n, &mut new);
            a = batch(&clock, n, &mut old);
        }
        println!("{label},{i},{n},{},{},{},{}", a.0, b.0, a.1, b.1);
    }
}
