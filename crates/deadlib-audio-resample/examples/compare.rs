//! Paired benchmark of the exact production Rubato configuration.
//! Run with: cargo run --release -p deadlib-audio-resample --example compare
//! Optional arguments: trials, blocks per streaming trial.
use deadlib_audio_resample::Resampler as Candidate;
use rubato::audioadapter_buffers::direct::SequentialSliceOfVecs;
use rubato::{
    Adjustable, Async, FixedAsync, Indexing, Resampler, SincInterpolationParameters,
    SincInterpolationType, WindowFunction,
};
use std::alloc::{GlobalAlloc, Layout, System};
use std::hint::black_box;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::time::Instant;

const BLOCK: usize = 256;
const INPUT: usize = 65536;
static ALLOCS: AtomicU64 = AtomicU64::new(0);
static BYTES: AtomicU64 = AtomicU64::new(0);

struct CountAllocator;

// SAFETY: all allocator operations forward the original pointer and layout to
// System. Counters track requested allocation/reallocation bytes only.
unsafe impl GlobalAlloc for CountAllocator {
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
static ALLOCATOR: CountAllocator = CountAllocator;

#[cfg(windows)]
fn thread_cycles() -> Option<u64> {
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetCurrentThread() -> *mut std::ffi::c_void;
        fn QueryThreadCycleTime(thread: *mut std::ffi::c_void, cycles: *mut u64) -> i32;
    }
    let mut cycles = 0;
    // SAFETY: the pseudo-handle is valid for this thread and cycles is writable.
    (unsafe { QueryThreadCycleTime(GetCurrentThread(), &mut cycles) } != 0).then_some(cycles)
}

#[cfg(not(windows))]
fn thread_cycles() -> Option<u64> {
    // Do not call wall-clock or TSC ticks CPU cycles. Use OS performance
    // counters (e.g. perf stat -e cycles) for additional platform measurements.
    None
}

#[derive(Clone, Copy)]
struct Case {
    name: &'static str,
    ratio: f64,
    relative: f64,
    channels: usize,
    changes: bool,
}

const CASES: &[Case] = &[
    Case {
        name: "44.1k->48k sfx stereo",
        ratio: 48000.0 / 44100.0,
        relative: 1.0,
        channels: 2,
        changes: false,
    },
    Case {
        name: "48k->44.1k sfx stereo",
        ratio: 44100.0 / 48000.0,
        relative: 1.0,
        channels: 2,
        changes: false,
    },
    Case {
        name: "22.05k->48k sfx mono",
        ratio: 48000.0 / 22050.0,
        relative: 1.0,
        channels: 1,
        changes: false,
    },
    Case {
        name: "96k->48k music stereo",
        ratio: 0.5,
        relative: 64.0,
        channels: 2,
        changes: false,
    },
    Case {
        name: "44.1k->48k music stereo",
        ratio: 48000.0 / 44100.0,
        relative: 64.0,
        channels: 2,
        changes: false,
    },
    Case {
        name: "48k 0.75x music stereo",
        ratio: 1.0 / 0.75,
        relative: 64.0,
        channels: 2,
        changes: false,
    },
    Case {
        name: "48k 1.5x music stereo",
        ratio: 1.0 / 1.5,
        relative: 64.0,
        channels: 2,
        changes: false,
    },
    Case {
        name: "48k changing speed stereo",
        ratio: 1.0,
        relative: 64.0,
        channels: 2,
        changes: true,
    },
    Case {
        name: "44.1k->48k 5.1",
        ratio: 48000.0 / 44100.0,
        relative: 64.0,
        channels: 6,
        changes: false,
    },
    Case {
        name: "48k->44.1k 7.1",
        ratio: 44100.0 / 48000.0,
        relative: 64.0,
        channels: 8,
        changes: false,
    },
    Case {
        name: "192k->48k stereo",
        ratio: 0.25,
        relative: 1.0,
        channels: 2,
        changes: false,
    },
    Case {
        name: "8k->48k mono",
        ratio: 6.0,
        relative: 1.0,
        channels: 1,
        changes: false,
    },
    Case {
        name: "48k 8x music stereo",
        ratio: 0.125,
        relative: 64.0,
        channels: 2,
        changes: false,
    },
    Case {
        name: "48k 0.05x music stereo",
        ratio: 20.0,
        relative: 64.0,
        channels: 2,
        changes: false,
    },
];

trait Engine: Sized {
    fn new(case: Case) -> Self;
    fn needed(&self) -> usize;
    fn output_max(&self) -> usize;
    fn process(
        &mut self,
        input: &[Vec<f32>],
        offset: usize,
        output: &mut [Vec<f32>],
    ) -> (usize, usize);
    fn change(&mut self, ratio: f64);
}

impl Engine for Candidate {
    fn new(case: Case) -> Self {
        Candidate::new(case.ratio, case.relative, case.channels).unwrap()
    }
    fn needed(&self) -> usize {
        self.input_frames_next()
    }
    fn output_max(&self) -> usize {
        self.output_frames_max()
    }
    fn process(
        &mut self,
        input: &[Vec<f32>],
        offset: usize,
        output: &mut [Vec<f32>],
    ) -> (usize, usize) {
        Candidate::process(self, input, offset, output).unwrap()
    }
    fn change(&mut self, ratio: f64) {
        self.set_resample_ratio(ratio, false).unwrap();
        self.reset();
        self.set_resample_ratio(ratio, false).unwrap();
    }
}

struct Reference(Async<f32>);

impl Engine for Reference {
    fn new(case: Case) -> Self {
        Self(
            Async::new_sinc(
                case.ratio,
                case.relative,
                &SincInterpolationParameters {
                    sinc_len: 256,
                    f_cutoff: Some(0.95),
                    interpolation: SincInterpolationType::Linear,
                    oversampling_factor: 128,
                    window: WindowFunction::BlackmanHarris2,
                },
                BLOCK,
                case.channels,
                FixedAsync::Output,
            )
            .unwrap(),
        )
    }
    fn needed(&self) -> usize {
        self.0.input_frames_next()
    }
    fn output_max(&self) -> usize {
        self.0.output_frames_max()
    }
    fn process(
        &mut self,
        input: &[Vec<f32>],
        offset: usize,
        output: &mut [Vec<f32>],
    ) -> (usize, usize) {
        let channels = self.0.nbr_channels();
        let input = SequentialSliceOfVecs::new(input, channels, offset + self.needed()).unwrap();
        let frames = self.output_max();
        let mut output = SequentialSliceOfVecs::new_mut(output, channels, frames).unwrap();
        let indexing = Indexing::new().input_offset(offset);
        self.0
            .process_into_buffer(&input, &mut output, Some(&indexing))
            .unwrap()
    }
    fn change(&mut self, ratio: f64) {
        self.0.set_resample_ratio(ratio, false).unwrap();
        self.0.reset();
        self.0.set_resample_ratio(ratio, false).unwrap();
    }
}

#[derive(Clone, Copy)]
struct Measurement {
    ns: f64,
    cycles: Option<f64>,
    allocs: u64,
    bytes: u64,
    consumed: usize,
}

fn measure(work: impl FnOnce() -> usize, units: usize) -> Measurement {
    let allocs = ALLOCS.load(Relaxed);
    let bytes = BYTES.load(Relaxed);
    let cycles = thread_cycles();
    let start = Instant::now();
    let consumed = work();
    let ns = start.elapsed().as_secs_f64() * 1e9 / units as f64;
    let cycles = cycles
        .zip(thread_cycles())
        .map(|(before, after)| (after - before) as f64 / units as f64);
    Measurement {
        ns,
        cycles,
        allocs: ALLOCS.load(Relaxed) - allocs,
        bytes: BYTES.load(Relaxed) - bytes,
        consumed,
    }
}

fn input(channels: usize) -> Vec<Vec<f32>> {
    let mut state = 0x5bad_1717_u32;
    (0..channels)
        .map(|channel| {
            (0..INPUT)
                .map(|i| {
                    state ^= state << 13;
                    state ^= state >> 17;
                    state ^= state << 5;
                    let t = (i + channel * 11) as f32;
                    let noise = (state as i32 as f32) / (i32::MAX as f32);
                    let signal = 0.45 * (t * 0.047).sin()
                        + 0.22 * (t * 0.331).sin()
                        + 0.15 * noise
                        + if i % 997 == 0 { 0.16 } else { 0.0 };
                    (signal * 32767.0).round() / 32768.0
                })
                .collect()
        })
        .collect()
}

fn run_blocks<E: Engine>(
    engine: &mut E,
    case: Case,
    input: &[Vec<f32>],
    output: &mut [Vec<f32>],
    blocks: usize,
) -> usize {
    let mut offset = 0;
    let mut consumed = 0;
    for block in 0..blocks {
        if case.changes && block % 32 == 0 {
            let ratios = [1.0, 0.75, 1.25, 0.5, 2.0];
            engine.change(ratios[(block / 32) % ratios.len()]);
        }
        let need = engine.needed();
        if offset + need > INPUT {
            offset = 0;
        }
        let (used, produced) = engine.process(black_box(input), offset, output);
        assert_eq!((used, produced), (need, BLOCK));
        offset += used;
        consumed += used;
        black_box(&*output);
    }
    consumed
}

fn streaming<E: Engine>(case: Case, input: &[Vec<f32>], blocks: usize) -> Measurement {
    let mut engine = E::new(case);
    let mut output = vec![vec![0.0; engine.output_max()]; case.channels];
    run_blocks(&mut engine, case, input, &mut output, 64);
    // New identical stream state for each measurement; reset is also a real
    // production operation when switching rate or looping a song.
    engine.change(case.ratio);
    measure(
        || run_blocks(&mut engine, case, input, &mut output, blocks),
        blocks * BLOCK * case.channels,
    )
}

fn construction<E: Engine>(case: Case, count: usize) -> Measurement {
    // Warm up runtime CPU feature detection before measuring construction.
    black_box(E::new(case));
    measure(
        || {
            for _ in 0..count {
                // Constructor plus destruction, excluding caller-owned I/O.
                black_box(E::new(black_box(case)));
            }
            0
        },
        count,
    )
}

fn median(mut values: Vec<f64>) -> f64 {
    values.sort_by(f64::total_cmp);
    values[values.len() / 2]
}

fn stats(label: &str, a: &[Measurement], b: &[Measurement], units: usize, stream: bool) -> bool {
    assert!(a.iter().zip(b).all(|(a, b)| a.consumed == b.consumed));
    let a_ns = median(a.iter().map(|m| m.ns).collect());
    let b_ns = median(b.iter().map(|m| m.ns).collect());
    let paired = a
        .iter()
        .zip(b)
        .map(|(a, b)| b.ns / a.ns)
        .collect::<Vec<_>>();
    let low = paired.iter().copied().fold(f64::INFINITY, f64::min);
    let high = paired.iter().copied().fold(0.0, f64::max);
    let time_ratio = median(paired);
    let a_cycles = a
        .iter()
        .map(|m| m.cycles)
        .collect::<Option<Vec<_>>>()
        .map(median);
    let b_cycles = b
        .iter()
        .map(|m| m.cycles)
        .collect::<Option<Vec<_>>>()
        .map(median);
    let cycle_gate = a_cycles.zip(b_cycles).is_some_and(|(a, b)| b <= a);
    let cycles = match a_cycles.zip(b_cycles) {
        Some((a, b)) => format!("{a:.2} -> {b:.2} ({:.3}x)", b / a),
        None => "unavailable".into(),
    };
    let a_allocs = a.iter().map(|m| m.allocs).max().unwrap();
    let b_allocs = b.iter().map(|m| m.allocs).max().unwrap();
    let a_bytes = a.iter().map(|m| m.bytes).max().unwrap();
    let b_bytes = b.iter().map(|m| m.bytes).max().unwrap();
    let alloc_gate = b_allocs <= a_allocs && b_bytes <= a_bytes;
    println!(
        "{label}: {:.2} -> {:.2} ns/{} (paired {:.3}x, range {:.3}..{:.3}); cycles {cycles}; allocs {} -> {}, bytes {} -> {} per trial ({units} {})",
        a_ns,
        b_ns,
        if stream { "sample" } else { "construct" },
        time_ratio,
        low,
        high,
        a_allocs,
        b_allocs,
        a_bytes,
        b_bytes,
        if stream { "samples" } else { "constructs" }
    );
    if stream {
        println!(
            "  throughput: {:.3} -> {:.3} Msample/s",
            1000.0 / a_ns,
            1000.0 / b_ns
        );
    }
    // No blanket tolerance: small differences can be noise, so a failed gate
    // calls for another controlled run rather than automatic acceptance.
    time_ratio <= 1.0 && b_ns <= a_ns && cycle_gate && alloc_gate && (!stream || b_allocs == 0)
}

fn main() {
    let mut args = std::env::args().skip(1);
    let trials: usize = args.next().map(|v| v.parse().unwrap()).unwrap_or(9);
    let blocks: usize = args.next().map(|v| v.parse().unwrap()).unwrap_or(512);
    assert!(trials >= 3 && trials % 2 == 1 && blocks >= 64);
    let constructs = 8;
    println!(
        "Rubato 5.1.0 vs deadlib; trials={trials}, blocks={blocks}, construction repetitions={constructs}, target={}-{}",
        std::env::consts::ARCH,
        std::env::consts::OS
    );
    println!("Cycles are QueryThreadCycleTime on Windows; otherwise unavailable.");
    #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
    println!(
        "AVX={}, FMA={}, SSE3={}",
        std::arch::is_x86_feature_detected!("avx"),
        std::arch::is_x86_feature_detected!("fma"),
        std::arch::is_x86_feature_detected!("sse3")
    );
    let mut passed = true;
    for &case in CASES {
        let input = input(case.channels);
        let mut reference = Vec::with_capacity(trials);
        let mut candidate = Vec::with_capacity(trials);
        let mut reference_setup = Vec::with_capacity(trials);
        let mut candidate_setup = Vec::with_capacity(trials);
        for trial in 0..trials {
            let (r, c, rs, cs) = if trial % 2 == 0 {
                let r = streaming::<Reference>(case, &input, blocks);
                let c = streaming::<Candidate>(case, &input, blocks);
                let rs = construction::<Reference>(case, constructs);
                let cs = construction::<Candidate>(case, constructs);
                (r, c, rs, cs)
            } else {
                let c = streaming::<Candidate>(case, &input, blocks);
                let r = streaming::<Reference>(case, &input, blocks);
                let cs = construction::<Candidate>(case, constructs);
                let rs = construction::<Reference>(case, constructs);
                (r, c, rs, cs)
            };
            reference.push(r);
            candidate.push(c);
            reference_setup.push(rs);
            candidate_setup.push(cs);
        }
        let steady = stats(
            case.name,
            &reference,
            &candidate,
            blocks * BLOCK * case.channels,
            true,
        );
        let setup = stats(
            "  setup",
            &reference_setup,
            &candidate_setup,
            constructs,
            false,
        );
        println!(
            "  strict gate: streaming={}, setup={}",
            if steady { "PASS" } else { "FAIL/UNPROVEN" },
            if setup { "PASS" } else { "FAIL/UNPROVEN" }
        );
        passed &= steady && setup;
    }
    println!(
        "Overall strict gate: {}",
        if passed { "PASS" } else { "FAIL/UNPROVEN" }
    );
    if !passed {
        std::process::exit(1);
    }
}
