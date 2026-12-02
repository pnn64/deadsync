//! Opt-in release benchmark for the SOLA worker. Run with:
//! cargo test -p deadlib-audio --release --lib sola_cycle_bench -- --ignored --nocapture
use super::*;
use std::hint::black_box;

#[link(name = "kernel32")]
unsafe extern "system" {
    fn GetCurrentThread() -> *mut std::ffi::c_void;
    fn QueryThreadCycleTime(thread: *mut std::ffi::c_void, cycles: *mut u64) -> i32;
    fn SetThreadAffinityMask(thread: *mut std::ffi::c_void, mask: usize) -> usize;
}

fn cycles() -> u64 {
    let mut count = 0;
    // SAFETY: the current thread pseudo-handle is valid; count is writable.
    assert_ne!(
        unsafe { QueryThreadCycleTime(GetCurrentThread(), &mut count) },
        0
    );
    count
}

fn measure(name: &str, repeats: usize, mut run: impl FnMut()) {
    for _ in 0..repeats / 10 + 1 {
        run();
    }
    let mut samples = [0.0; 7];
    for sample in &mut samples {
        let start = cycles();
        for _ in 0..repeats {
            run();
        }
        *sample = (cycles() - start) as f64 / repeats as f64;
    }
    samples.sort_by(f64::total_cmp);
    println!(
        "{name:24} {:10.2} cycles/op [{:.2}, {:.2}]",
        samples[3], samples[0], samples[6]
    );
}

fn noise(len: usize, mut seed: u32) -> Vec<i16> {
    (0..len)
        .map(|_| {
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            (seed >> 16) as i16
        })
        .collect()
}

fn run_stream(
    stretch: &mut SolaStretcher,
    input: &[i16],
    out: &mut [Vec<f32>],
    mut observe: impl FnMut(&[Vec<f32>], usize),
) {
    stretch.reset();
    let mut drain = |stretch: &mut SolaStretcher| {
        loop {
            for ch in &mut *out {
                ch.clear();
            }
            let frames = stretch.pull(out, 256);
            if frames == 0 {
                break;
            }
            observe(out, frames);
        }
    };
    for packet in input.chunks(1152) {
        stretch.push_interleaved_i16(black_box(packet));
        drain(stretch);
    }
    stretch.finish();
    drain(stretch);
}

fn bench_stream(name: &str, input: &[i16], rate: f32, repeats: usize) {
    let mut stretch = SolaStretcher::new(2, 48_000);
    stretch.set_speed_ratio(rate);
    let mut out = vec![Vec::with_capacity(256); 2];
    let mut hash = 0xcbf29ce484222325u64;
    let mut total = 0;
    run_stream(&mut stretch, input, &mut out, |out, frames| {
        total += frames;
        for ch in out {
            for sample in ch {
                hash = (hash ^ u64::from(sample.to_bits())).wrapping_mul(0x100000001b3);
            }
        }
    });
    println!("{name:24} {total} frames, PCM {hash:016x}");
    measure(name, repeats, || {
        run_stream(&mut stretch, input, &mut out, |out, frames| {
            black_box((out, frames));
        });
    });
}

#[test]
#[ignore = "manual release benchmark"]
fn sola_cycle_bench() {
    // Pin only when requested, and restore the original affinity afterward.
    let prior = std::env::var("DEADLIB_AUDIO_BENCH_CPU").ok().map(|cpu| {
        let mask = 1usize << cpu.parse::<u32>().unwrap();
        // SAFETY: the mask selects an explicitly requested logical CPU.
        let previous = unsafe { SetThreadAffinityMask(GetCurrentThread(), mask) };
        assert_ne!(previous, 0);
        previous
    });
    for (name, len, amplitude) in [
        ("noise360", 360, 1),
        ("quiet360", 360, 16),
        ("noise720", 720, 1),
        ("quiet720", 720, 16),
    ] {
        let buffer: Vec<_> = noise(len * 2, 13)
            .into_iter()
            .map(|x| x / amplitude)
            .collect();
        let pattern: Vec<_> = noise(len, 47).into_iter().map(|x| x / amplitude).collect();
        measure(name, 300, || {
            black_box(find_closest_match(black_box(&buffer), black_box(&pattern)));
        });
    }
    let buffer = noise(720, 39);
    let flat = vec![0; 360];
    measure("silence-transition", 300, || {
        black_box(find_closest_match(black_box(&buffer), black_box(&flat)));
    });
    let silent_buffer = flat.repeat(2);
    measure("silence", 100_000, || {
        black_box(find_closest_match(
            black_box(&silent_buffer),
            black_box(&flat),
        ));
    });
    // A close but imperfect match early in the search leaves a tight bound.
    let pattern = noise(360, 43);
    let mut near = noise(720, 41);
    near[17..377].copy_from_slice(&pattern);
    near[17] ^= 1;
    measure("near-match360", 2000, || {
        black_box(find_closest_match(black_box(&near), black_box(&pattern)));
    });
    // A high-energy mismatch followed by a matching window at 96 kHz.
    let mut pattern = vec![i16::MIN; 720];
    pattern[719] = i16::MIN + 1;
    let mut crossing = vec![i16::MAX; 1440];
    crossing[720..].copy_from_slice(&pattern);
    measure("fallback-crossing720", 100, || {
        black_box(find_closest_match(
            black_box(&crossing),
            black_box(&pattern),
        ));
    });
    // At 96 kHz a clipped, high-energy window can exceed 512 units on
    // the first offset, then enter the exact range on the next offset.
    let pattern: Vec<_> = noise(720, 59)
        .into_iter()
        .enumerate()
        .map(|(i, value)| {
            let amplitude = 20_000 + (value.unsigned_abs() / 4) as i16;
            if i % 2 == 0 { amplitude } else { -amplitude }
        })
        .collect();
    let mut crossing = noise(1440, 61);
    for (dst, &src) in crossing[1..721].iter_mut().zip(&pattern) {
        *dst = src / 2;
    }
    measure("fallback-early720", 300, || {
        black_box(find_closest_match(
            black_box(&crossing),
            black_box(&pattern),
        ));
    });
    let prev = noise(1440, 7);
    let current = noise(1440, 19);
    let weights: Vec<_> = (0..1440).map(|i| i as f32 / 1440.0).collect();
    for frames in [256, 1440] {
        let mut out = Vec::with_capacity(frames);
        measure(&format!("crossfade-{frames}"), 20_000, || {
            out.clear();
            append_crossfade(
                black_box(&prev[..frames]),
                black_box(&current[..frames]),
                black_box(&weights[..frames]),
                &mut out,
            );
            black_box(&out);
        });
        measure(&format!("identity-{frames}"), 20_000, || {
            out.clear();
            let input = black_box(&prev[..frames]);
            append_crossfade(input, input, black_box(&weights[..frames]), &mut out);
            black_box(&out);
        });
    }
    for channels in [2, 6, 8, 16] {
        for frames in [576, 4096] {
            let input = noise(frames * channels, 99);
            let mut stretch = SolaStretcher::new(channels, 48_000);
            measure(&format!("unpack-{channels}ch-{frames}"), 4000, || {
                stretch.reset();
                stretch.push_interleaved_i16(black_box(&input));
                black_box(&stretch.state);
            });
        }
    }
    for (name, quiet, dual_mono) in [
        ("stream-stereo", false, false),
        ("stream-quiet", true, false),
        ("stream-dual-mono", false, true),
    ] {
        let input: Vec<_> = (0..48_000)
            .flat_map(|i| {
                let t = i as f32 / 48_000.0;
                let amplitude = if quiet { 512.0 } else { 14_000.0 };
                let left = (amplitude * (t * 440.0 * std::f32::consts::TAU).sin()) as i16;
                let right = if dual_mono {
                    left
                } else {
                    (amplitude * (t * 659.0 * std::f32::consts::TAU).sin()) as i16
                };
                [left, right]
            })
            .collect();
        bench_stream(name, &input, 1.25, 16);
    }
    // Optional real stereo PCM (48 kHz, signed 16-bit little endian).
    if let Some(path) = std::env::var_os("DEADLIB_AUDIO_BENCH_PCM") {
        let bytes = std::fs::read(path).unwrap();
        assert_eq!(bytes.len() % 4, 0);
        let input: Vec<_> = bytes
            .as_chunks::<2>()
            .0
            .iter()
            .map(|b| i16::from_le_bytes(*b))
            .collect();
        bench_stream("music-1.25x", &input, 1.25, 4);
        bench_stream("music-0.75x", &input, 0.75, 4);
    }
    if let Some(mask) = prior {
        // SAFETY: mask is the previously valid affinity for the same thread.
        assert_ne!(
            unsafe { SetThreadAffinityMask(GetCurrentThread(), mask) },
            0
        );
    }
}
