//! Paired release benchmark of the production I | TRUE_PEAK PCM16 workload.
//! cargo run --release -p deadlib-audio-loudness --example compare -- 7 20
//! Arguments: paired trials, seconds of audio per streaming trial.
use deadlib_audio_loudness::Analyzer;
use ebur128::{EbuR128, Mode};
use std::alloc::{GlobalAlloc, Layout, System};
use std::f64::consts::TAU;
use std::hint::black_box;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::time::Instant;

static ALLOCS: AtomicU64 = AtomicU64::new(0);
static BYTES: AtomicU64 = AtomicU64::new(0);
struct Counter;
// SAFETY: all operations pass the original pointer and layout to System.
unsafe impl GlobalAlloc for Counter {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        ALLOCS.fetch_add(1, Relaxed);
        BYTES.fetch_add(layout.size() as u64, Relaxed);
        unsafe { System.alloc(layout) }
    }
    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        ALLOCS.fetch_add(1, Relaxed);
        BYTES.fetch_add(layout.size() as u64, Relaxed);
        unsafe { System.alloc_zeroed(layout) }
    }
    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, size: usize) -> *mut u8 {
        ALLOCS.fetch_add(1, Relaxed);
        BYTES.fetch_add(size as u64, Relaxed);
        unsafe { System.realloc(ptr, layout, size) }
    }
    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        unsafe { System.dealloc(ptr, layout) }
    }
}
#[global_allocator]
static ALLOCATOR: Counter = Counter;

#[cfg(windows)]
fn thread_cycles() -> Option<u64> {
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetCurrentThread() -> *mut std::ffi::c_void;
        fn QueryThreadCycleTime(thread: *mut std::ffi::c_void, cycles: *mut u64) -> i32;
    }
    let mut cycles = 0;
    // SAFETY: current-thread pseudo-handle and valid writable output.
    (unsafe { QueryThreadCycleTime(GetCurrentThread(), &mut cycles) } != 0).then_some(cycles)
}

#[cfg(not(windows))]
fn thread_cycles() -> Option<u64> {
    // No fabricated "cycles" from a wall clock or the TSC.
    None
}

#[derive(Clone, Copy)]
struct Case {
    rate: u32,
    channels: u32,
    packet: usize,
    signal: Signal,
}

#[derive(Clone, Copy, Debug)]
enum Signal {
    Music,
    Noise,
    Silence,
}

const CASES: &[Case] = &[
    Case {
        rate: 22050,
        channels: 1,
        packet: 1152,
        signal: Signal::Music,
    },
    Case {
        rate: 44100,
        channels: 1,
        packet: 1152,
        signal: Signal::Music,
    },
    Case {
        rate: 48000,
        channels: 1,
        packet: 960,
        signal: Signal::Music,
    },
    Case {
        rate: 44100,
        channels: 2,
        packet: 1152,
        signal: Signal::Music,
    },
    Case {
        rate: 48000,
        channels: 2,
        packet: 960,
        signal: Signal::Music,
    },
    Case {
        rate: 48000,
        channels: 2,
        packet: 4096,
        signal: Signal::Noise,
    },
    Case {
        rate: 48000,
        channels: 2,
        packet: 960,
        signal: Signal::Silence,
    },
    Case {
        rate: 48000,
        channels: 6,
        packet: 4096,
        signal: Signal::Music,
    },
    Case {
        rate: 48000,
        channels: 8,
        packet: 4096,
        signal: Signal::Music,
    },
    Case {
        rate: 96000,
        channels: 2,
        packet: 4096,
        signal: Signal::Music,
    },
    Case {
        rate: 192000,
        channels: 2,
        packet: 4096,
        signal: Signal::Music,
    },
];

fn input(case: Case, seconds: usize) -> Vec<i16> {
    let mut random = 0x726e_2bcd_5113_8497u64;
    let mut v = Vec::with_capacity(case.rate as usize * seconds * case.channels as usize);
    for frame in 0..case.rate as usize * seconds {
        for ch in 0..case.channels {
            random ^= random << 13;
            random ^= random >> 7;
            random ^= random << 17;
            let x = match case.signal {
                Signal::Silence => 0,
                Signal::Noise => random as i16,
                Signal::Music => {
                    let t = frame as f64 / case.rate as f64;
                    let phase = f64::from(ch) * 0.21;
                    let beat = 0.3 + 0.7 * ((t * TAU * 2.0).sin().abs());
                    let envelope =
                        [0.8, 0.015, 0.5, 0.0, 0.8, 0.25][(frame / case.rate as usize) % 6];
                    let s = (t * TAU * 75.0 + phase).sin() * 0.35
                        + (t * TAU * 440.0 + phase).sin() * 0.25
                        + (t * TAU * 5000.0 + phase).sin() * 0.15
                        + f64::from(random as i16) * (0.25 / 32768.0);
                    (s * beat * envelope * 32767.0) as i16
                }
            };
            v.push(x);
        }
    }
    v
}

trait Engine: Sized {
    fn new(case: Case) -> Self;
    fn add(&mut self, pcm: &[i16]);
    fn result(&self, channels: u32) -> [u32; 9];
}

impl Engine for Analyzer {
    fn new(c: Case) -> Self {
        Analyzer::new(c.channels, c.rate).unwrap()
    }
    fn add(&mut self, pcm: &[i16]) {
        self.add_frames_i16(pcm).unwrap();
    }
    fn result(&self, channels: u32) -> [u32; 9] {
        let mut out = [0; 9];
        out[0] = (self.loudness_global().unwrap() as f32).to_bits();
        for ch in 0..channels {
            out[ch as usize + 1] = (self.true_peak(ch).unwrap() as f32).to_bits();
        }
        out
    }
}

impl Engine for EbuR128 {
    fn new(c: Case) -> Self {
        EbuR128::new(c.channels, c.rate, Mode::I | Mode::TRUE_PEAK).unwrap()
    }
    fn add(&mut self, pcm: &[i16]) {
        self.add_frames_i16(pcm).unwrap();
    }
    fn result(&self, channels: u32) -> [u32; 9] {
        let mut out = [0; 9];
        out[0] = (self.loudness_global().unwrap() as f32).to_bits();
        for ch in 0..channels {
            out[ch as usize + 1] = (self.true_peak(ch).unwrap() as f32).to_bits();
        }
        out
    }
}

#[derive(Clone, Copy)]
struct Measure {
    seconds: f64,
    cycles: Option<u64>,
    allocs: u64,
    bytes: u64,
}

fn measure<T>(f: impl FnOnce() -> T) -> (Measure, T) {
    let ac = ALLOCS.load(Relaxed);
    let by = BYTES.load(Relaxed);
    let start_cycle = thread_cycles();
    let start = Instant::now();
    let result = black_box(f());
    let seconds = start.elapsed().as_secs_f64();
    let cycles = start_cycle.zip(thread_cycles()).map(|(a, b)| b - a);
    (
        Measure {
            seconds,
            cycles,
            allocs: ALLOCS.load(Relaxed) - ac,
            bytes: BYTES.load(Relaxed) - by,
        },
        result,
    )
}

fn streaming<E: Engine>(case: Case, data: &[i16]) -> (Measure, [u32; 9]) {
    let mut analyzer = E::new(case);
    measure(|| {
        for packet in black_box(data).chunks(case.packet * case.channels as usize) {
            analyzer.add(packet);
        }
        analyzer.result(case.channels)
    })
}

const SETUP_BATCH: usize = 200;
fn setup<E: Engine>(case: Case) -> Measure {
    measure(|| {
        for _ in 0..SETUP_BATCH {
            drop(black_box(E::new(black_box(case))));
        }
    })
    .0
}

fn median(mut measurements: Vec<Measure>) -> Measure {
    let mid = measurements.len() / 2;
    measurements.sort_by(|a, b| a.seconds.total_cmp(&b.seconds));
    let seconds = measurements[mid].seconds;
    let cycles = if measurements.iter().all(|m| m.cycles.is_some()) {
        measurements.sort_by_key(|m| m.cycles);
        measurements[mid].cycles
    } else {
        None
    };
    measurements.sort_by_key(|m| m.allocs);
    let allocs = measurements[mid].allocs;
    measurements.sort_by_key(|m| m.bytes);
    Measure {
        seconds,
        cycles,
        allocs,
        bytes: measurements[mid].bytes,
    }
}

fn report(label: &str, a: Measure, b: Measure, units: f64) {
    let cycle_ratio = a.cycles.zip(b.cycles).map(|(a, b)| b as f64 / a as f64);
    println!(
        "  {label:6}  baseline/candidate time={:.4}x  throughput={:.3}/{:.3} Munit/s  cycles={:?}/{:?} ratio={}  allocs={}/{} bytes={}/{}",
        a.seconds / b.seconds,
        units / a.seconds / 1e6,
        units / b.seconds / 1e6,
        a.cycles,
        b.cycles,
        cycle_ratio
            .map(|r| format!("{r:.4}"))
            .unwrap_or_else(|| "n/a".into()),
        a.allocs,
        b.allocs,
        a.bytes,
        b.bytes,
    );
}

fn range(label: &str, old: &[Measure], new: &[Measure]) {
    let (min, max) = old
        .iter()
        .zip(new)
        .map(|(a, b)| a.seconds / b.seconds)
        .fold((f64::INFINITY, 0.0_f64), |(min, max), v| {
            (min.min(v), max.max(v))
        });
    println!("  {label:6}  paired speedup range: {min:.4}x..{max:.4}x");
}

fn main() {
    let args: Vec<_> = std::env::args().skip(1).collect();
    let trials: usize = args.first().map_or(7, |s| s.parse().unwrap());
    let seconds: usize = args.get(1).map_or(20, |s| s.parse().unwrap());
    assert!(trials >= 3 && seconds >= 1);
    println!(
        "Paired release loudness benchmark: {trials} trials, {seconds}s input per trial; setup {SETUP_BATCH} constructors/trial"
    );
    println!(
        "Ratios: time >1 is faster, candidate/baseline cycles <=1 is better. Units: PCM samples (stream), constructors (setup)."
    );
    let mut stream_fail = 0;
    let mut setup_fail = 0;
    for &case in CASES {
        let data = input(case, seconds);
        let (_, expected) = streaming::<EbuR128>(case, &data);
        let (_, actual) = streaming::<Analyzer>(case, &data);
        assert_eq!(
            actual, expected,
            "warmup parity {}Hz {}ch",
            case.rate, case.channels
        );
        let _ = setup::<EbuR128>(case);
        let _ = setup::<Analyzer>(case);
        let mut old = Vec::with_capacity(trials);
        let mut new = Vec::with_capacity(trials);
        let mut old_setup = Vec::with_capacity(trials);
        let mut new_setup = Vec::with_capacity(trials);
        for i in 0..trials {
            let ((a, expected), (b, actual), s1, s2) = if i % 2 == 0 {
                let a = streaming::<EbuR128>(case, &data);
                let b = streaming::<Analyzer>(case, &data);
                let s1 = setup::<EbuR128>(case);
                let s2 = setup::<Analyzer>(case);
                (a, b, s1, s2)
            } else {
                let b = streaming::<Analyzer>(case, &data);
                let a = streaming::<EbuR128>(case, &data);
                let s2 = setup::<Analyzer>(case);
                let s1 = setup::<EbuR128>(case);
                (a, b, s1, s2)
            };
            assert_eq!(
                actual, expected,
                "timed parity {}Hz {}ch",
                case.rate, case.channels
            );
            old.push(a);
            new.push(b);
            old_setup.push(s1);
            new_setup.push(s2);
        }
        println!(
            "{}Hz {}ch packet={} {:?}",
            case.rate, case.channels, case.packet, case.signal
        );
        range("stream", &old, &new);
        range("setup", &old_setup, &new_setup);
        let a = median(old);
        let b = median(new);
        let s1 = median(old_setup);
        let s2 = median(new_setup);
        report("stream", a, b, data.len() as f64);
        report("setup", s1, s2, SETUP_BATCH as f64);
        let passes = |a: Measure, b: Measure| {
            b.seconds <= a.seconds
                && b.allocs <= a.allocs
                && b.bytes <= a.bytes
                && a.cycles.zip(b.cycles).is_none_or(|(a, b)| b <= a)
        };
        stream_fail += usize::from(!passes(a, b));
        setup_fail += usize::from(!passes(s1, s2));
    }
    println!(
        "strict median gates: stream {}/{} pass, setup {}/{} pass",
        CASES.len() - stream_fail,
        CASES.len(),
        CASES.len() - setup_fail,
        CASES.len()
    );
    if stream_fail != 0 || setup_fail != 0 {
        std::process::exit(1);
    }
}
