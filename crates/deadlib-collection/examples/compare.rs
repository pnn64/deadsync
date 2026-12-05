//! Run with `cargo run --release -p deadlib-collection --example compare`.
//! Alternates reference and candidate first, with matching output checks.
use std::{hint::black_box, sync::Arc, time::Instant};
const ITERS: usize = 200_000;
macro_rules! suite {
    ($module:ident,$small:path,$array:path) => {
        mod $module {
            use super::*;
            use $array as ArrayVec;
            use $small as SmallVec;
            #[inline(never)]
            pub fn run(case: &str, n: usize) -> (f64, u64) {
                let mut sum = 0u64;
                let start = Instant::now();
                match case {
                    "inline_push" | "spill_push" => {
                        for _ in 0..ITERS {
                            let mut v = SmallVec::<[u64; 8]>::new();
                            for i in 0..black_box(n) {
                                v.push(black_box(i as u64))
                            }
                            sum = sum.wrapping_add(black_box(v.as_slice()).iter().sum::<u64>());
                        }
                    }
                    "inline_reuse" | "spill_reuse" => {
                        let mut v = SmallVec::<[u64; 8]>::new();
                        for _ in 0..ITERS {
                            v.clear();
                            for i in 0..black_box(n) {
                                v.push(black_box(i as u64))
                            }
                            sum = sum.wrapping_add(black_box(v.as_slice()).iter().sum::<u64>());
                        }
                    }
                    "bytes" => {
                        let bytes = [17u8; 128];
                        for _ in 0..ITERS {
                            let mut v = SmallVec::<[u8; 64]>::new();
                            v.extend_from_slice(black_box(&bytes[..n]));
                            v.push(9);
                            sum += black_box(v.as_slice())[n] as u64;
                        }
                    }
                    "owned" => {
                        let value = Arc::new(19u64);
                        for _ in 0..ITERS {
                            let mut v = SmallVec::<[Arc<u64>; 4]>::new();
                            for _ in 0..black_box(n) {
                                v.push(value.clone());
                            }
                            let clone = black_box(v.clone());
                            sum += clone.into_iter().map(|x| *x).sum::<u64>();
                        }
                    }
                    "fixed_push" => {
                        for _ in 0..ITERS {
                            let mut v = ArrayVec::<u64, 64>::new();
                            for i in 0..black_box(n) {
                                v.push(black_box(i as u64));
                            }
                            sum = sum.wrapping_add(black_box(v.as_slice()).iter().sum::<u64>());
                        }
                    }
                    "repeat" => {
                        for _ in 0..ITERS {
                            let v = SmallVec::<[usize; 96]>::from_elem(black_box(19), black_box(n));
                            sum += black_box(v.as_slice()).iter().sum::<usize>() as u64;
                        }
                    }
                    "dedup" => {
                        let values: [u32; 32] = std::array::from_fn(|i| (i / 3) as u32);
                        for _ in 0..ITERS {
                            let mut v = SmallVec::<[u32; 16]>::from_slice(black_box(&values[..n]));
                            v.dedup();
                            sum += black_box(v.as_slice()).iter().sum::<u32>() as u64;
                        }
                    }
                    _ => unreachable!(),
                }
                (
                    start.elapsed().as_secs_f64() * 1e9 / ITERS as f64,
                    black_box(sum),
                )
            }
        }
    };
}
suite!(reference, smallvec::SmallVec, arrayvec::ArrayVec);
suite!(
    candidate,
    deadlib_collection::SmallVec,
    deadlib_collection::ArrayVec
);
fn main() {
    let cases = [
        ("inline_push", 4),
        ("inline_push", 8),
        ("spill_push", 19),
        ("inline_reuse", 6),
        ("spill_reuse", 24),
        ("bytes", 24),
        ("bytes", 48),
        ("bytes", 96),
        ("owned", 3),
        ("owned", 9),
        ("fixed_push", 8),
        ("fixed_push", 64),
        ("repeat", 16),
        ("repeat", 96),
        ("dedup", 12),
        ("dedup", 32),
    ];
    for (case, n) in cases {
        let _ = reference::run(case, n);
        let _ = candidate::run(case, n);
        for i in 0..15 {
            let (a, b) = if i % 2 == 0 {
                (reference::run(case, n), candidate::run(case, n))
            } else {
                let b = candidate::run(case, n);
                let a = reference::run(case, n);
                (a, b)
            };
            assert_eq!(a.1, b.1);
            println!("{case}-{n},reference,{i},{:.4},{}", a.0, a.1);
            println!("{case}-{n},candidate,{i},{:.4},{}", b.0, b.1);
        }
    }
}
