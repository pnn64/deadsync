//! Release A/B comparison using retained DeadSync JSON fixtures.
use std::{
    fs,
    hint::black_box,
    path::{Path, PathBuf},
    time::Instant,
};

#[cfg(feature = "native")]
use deadlib_serialize::json as native;

#[cfg(windows)]
fn pin() {
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetCurrentThread() -> *mut core::ffi::c_void;
        fn SetThreadAffinityMask(thread: *mut core::ffi::c_void, mask: usize) -> usize;
    }
    // Benchmark worker only; production code does not set thread affinity.
    unsafe {
        SetThreadAffinityMask(GetCurrentThread(), 1 << 8);
    }
}

#[cfg(not(windows))]
fn pin() {}

fn collect(dir: &Path, files: &mut Vec<PathBuf>) {
    for entry in fs::read_dir(dir).unwrap().flatten() {
        let path = entry.path();
        if path.is_dir() {
            collect(&path, files);
        } else if path.extension().is_some_and(|ext| ext == "json") {
            files.push(path);
        }
    }
}

fn sample(root: &Path) -> [Vec<PathBuf>; 4] {
    let mut files = Vec::new();
    collect(&root.join("tests/fixtures"), &mut files);
    collect(
        &root.join("crates/deadsync-noteskin/tests/fixtures"),
        &mut files,
    );
    collect(&root.join("crates/deadlib-lua/tests/fixtures"), &mut files);
    files.sort();
    let mut groups: [Vec<PathBuf>; 4] = std::array::from_fn(|_| Vec::new());
    for path in files {
        let size = fs::metadata(&path).unwrap().len();
        let group = match size {
            0..=2047 => 0,
            2048..=65535 => 1,
            65536..=1048575 => 2,
            _ => 3,
        };
        groups[group].push(path);
    }
    for (group, limit) in groups.iter_mut().zip([48, 40, 16, 3]) {
        if group.len() > limit {
            *group = (0..limit)
                .map(|i| group[i * (group.len() - 1) / (limit - 1)].clone())
                .collect();
        }
    }
    groups
}

fn elapsed(mut work: impl FnMut(), iterations: usize) -> f64 {
    let time = Instant::now();
    for _ in 0..iterations {
        work();
    }
    time.elapsed().as_secs_f64() * 1e6 / iterations as f64
}

fn compare(
    name: &str,
    mut old: impl FnMut(),
    mut new: impl FnMut(),
    iterations: usize,
    pairs: usize,
) {
    old();
    new();
    for pair in 0..pairs {
        let (a, b) = if pair % 2 == 0 {
            (elapsed(&mut old, iterations), elapsed(&mut new, iterations))
        } else {
            let b = elapsed(&mut new, iterations);
            (elapsed(&mut old, iterations), b)
        };
        println!("{name},{pair},{a:.4},{b:.4}");
    }
}

fn main() {
    pin();
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let pairs = std::env::args()
        .nth(1)
        .and_then(|s| s.parse().ok())
        .unwrap_or(9);
    for (group, paths) in sample(&root).into_iter().enumerate() {
        let inputs: Vec<_> = paths
            .iter()
            .filter_map(|path| {
                let input = fs::read(path).unwrap();
                serde_json::from_slice::<serde_json::Value>(&input)
                    .ok()
                    .map(|old| (input, old))
            })
            .collect();
        let bytes: usize = inputs.iter().map(|(input, _)| input.len()).sum();
        if bytes == 0 {
            continue;
        }
        eprintln!("group {group}: {} files, {bytes} bytes", inputs.len());
        #[cfg(feature = "native")]
        let parsed: Vec<_> = inputs
            .iter()
            .map(|(input, old)| {
                let new = native::from_slice(input).unwrap();
                assert_eq!(native::to_string(&new), serde_json::to_string(old).unwrap());
                assert_eq!(
                    native::to_string_pretty(&new),
                    serde_json::to_string_pretty(old).unwrap()
                );
                new
            })
            .collect();
        let n = (1_500_000 / bytes).clamp(1, 200);
        let old = || {
            for (input, _) in &inputs {
                black_box(serde_json::from_slice::<serde_json::Value>(black_box(input)).unwrap());
            }
        };
        let new = || {
            #[cfg(feature = "native")]
            for (input, _) in &inputs {
                black_box(native::from_slice(black_box(input)).unwrap());
            }
            #[cfg(not(feature = "native"))]
            old();
        };
        compare(&format!("parse-{group}"), old, new, n, pairs);
        let old = || {
            for (_, value) in &inputs {
                black_box(serde_json::to_string(black_box(value)).unwrap());
            }
        };
        let new = || {
            #[cfg(feature = "native")]
            for value in &parsed {
                black_box(native::to_string(black_box(value)));
            }
            #[cfg(not(feature = "native"))]
            old();
        };
        compare(&format!("write-{group}"), old, new, n, pairs);
        let old = || {
            for (input, _) in &inputs {
                let value = serde_json::from_slice::<serde_json::Value>(black_box(input)).unwrap();
                black_box(serde_json::to_string(&value).unwrap());
            }
        };
        let new = || {
            #[cfg(feature = "native")]
            for (input, _) in &inputs {
                let value = native::from_slice(black_box(input)).unwrap();
                black_box(native::to_string(&value));
            }
            #[cfg(not(feature = "native"))]
            old();
        };
        compare(&format!("roundtrip-{group}"), old, new, n, pairs);
        let old = || {
            for (_, value) in &inputs {
                black_box(serde_json::to_string_pretty(black_box(value)).unwrap());
            }
        };
        let new = || {
            #[cfg(feature = "native")]
            for value in &parsed {
                black_box(native::to_string_pretty(black_box(value)));
            }
            #[cfg(not(feature = "native"))]
            old();
        };
        compare(&format!("pretty-{group}"), old, new, n, pairs);
    }
}
