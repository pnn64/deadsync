//! Release comparison for noteskin source loading, lookup, compilation, and animation.
//! Run with the same asset root and CPU affinity for both binaries.

#[path = "../../../tests/support/allocations.rs"]
#[allow(dead_code)]
mod allocations;

#[path = "../tests/support/bundle_eq.rs"]
mod bundle_eq;
#[path = "../../../tests/support/temp_dir.rs"]
mod temp_dir;

use deadsync_noteskin::{AnimationRate, SpriteFrameTiming, Style, compiled, compiler, itg, mine};
use std::hint::black_box;
use std::path::Path;

#[cfg(target_arch = "x86_64")]
fn ticks() -> u64 {
    use std::arch::x86_64::{_mm_lfence, _rdtsc};
    // Serialize the measurement boundary, with no fences inside the workload.
    unsafe {
        _mm_lfence();
        let value = _rdtsc();
        _mm_lfence();
        value
    }
}

#[cfg(not(target_arch = "x86_64"))]
fn ticks() -> u64 {
    panic!("this measurement requires an x86-64 timestamp counter")
}

fn measure(name: &str, batches: usize, units: usize, mut work: impl FnMut()) {
    work();
    let (_, churn) = allocations::measure(&mut work);
    let ops = (batches * units) as f64;
    print!(
        "{name},{},{},{}",
        churn.allocs, churn.reallocs, churn.allocated_bytes
    );
    for _ in 0..7 {
        let start = ticks();
        for _ in 0..batches {
            work();
        }
        let cost = (ticks() - start) as f64 / ops;
        print!(",{cost:.2}");
    }
    println!();
}

fn snapshot(root: &Path, output: &Path, reference: Option<&Path>) {
    std::fs::create_dir_all(output).unwrap();
    for game in ["dance", "pump"] {
        for skin in itg::discover_skins(&[root.to_path_buf()], game) {
            let data = itg::load_noteskin_data(root, game, &skin).unwrap();
            compiler::ensure_compiled(output, game, &data).unwrap();
            if let Some(reference) = reference {
                let candidate = compiler::load_compiled(output, game, &data).unwrap();
                let path =
                    compiled::compiled_bundle_path(reference, game, &skin, &candidate.source_hash);
                let baseline = compiled::load_compiled_bundle(&path).unwrap_or_else(|| {
                    panic!("missing or incompatible baseline bundle {}", path.display())
                });
                bundle_eq::equal_bundles(&baseline, &candidate);
                println!("{game}/{skin} {}", candidate.source_hash);
            }
        }
    }
}

fn main() {
    let mut args = std::env::args_os().skip(1);
    let root = args.next().expect("supply the path to assets/noteskins");
    let root = Path::new(&root);
    if let Some(output) = args.next() {
        return snapshot(
            root,
            Path::new(&output),
            args.next().as_deref().map(Path::new),
        );
    }

    println!(
        "case,allocs_per_batch,reallocs_per_batch,bytes_per_batch,tsc_ticks_per_op (7 samples)"
    );
    let skins = [
        ("dance", "cel"),
        ("dance", "enchantment"),
        ("pump", "delta"),
    ];
    let data: Vec<_> = skins
        .iter()
        .map(|&(game, skin)| itg::load_noteskin_data_cached(root, game, skin).unwrap())
        .collect();
    let path_requests = [
        ("Down", "Tap Note"),
        ("Up", "Hold Body Active"),
        ("DownLeft", "Tap Mine"),
        ("Left", "Receptor"),
        ("Down", "Missing"),
    ];
    measure(
        "path_warm",
        20_000,
        data.len() * path_requests.len(),
        || {
            for skin in black_box(&data) {
                for (button, element) in black_box(path_requests) {
                    black_box(skin.resolve_path(button, element));
                }
            }
        },
    );
    measure("path_cold", 60, data.len() * path_requests.len(), || {
        itg::clear_lookup_caches();
        for skin in black_box(&data) {
            for (button, element) in black_box(path_requests) {
                black_box(skin.resolve_path(button, element));
            }
        }
    });
    measure("source_load", 240, skins.len(), || {
        for (game, skin) in black_box(skins) {
            black_box(itg::load_noteskin_data(root, game, skin).unwrap());
        }
    });
    measure("source_hit", 80_000, skins.len(), || {
        for (game, skin) in black_box(skins) {
            black_box(itg::load_noteskin_data_cached(root, game, skin).unwrap());
        }
    });
    let queries = [
        ("NoteDisplay", "TapNoteAnimationLength"),
        ("NOTEDISPLAY", "holdbodyanimationlength"),
        ("down", "NoneCommand"),
        ("Global", "FallbackNoteSkin"),
        ("Unknown Section", "Missing"),
    ];
    measure("metric_lookup", 60_000, data.len() * queries.len(), || {
        for skin in black_box(&data) {
            for (section, key) in black_box(queries) {
                black_box(skin.metrics.get(section, key));
            }
        }
    });
    measure("metrics_projection", 10_000, data.len(), || {
        for skin in black_box(&data) {
            black_box(itg::note_display_metrics(&skin.metrics));
        }
    });

    let runtime = itg::ItgSkinRuntimeCache::default();
    let style = Style {
        num_cols: 4,
        num_players: 1,
    };
    let runtime_names = itg::discover_skins(&[root.to_path_buf()], "dance");
    let _residents: Vec<_> = runtime_names
        .iter()
        .map(|name| runtime.get_or_load(&style, name, || Ok(())).unwrap())
        .collect();
    let runtime_queries: Vec<_> = runtime_names
        .iter()
        .map(|name| name.to_ascii_uppercase())
        .collect();
    measure("runtime_hit", 55_000, runtime_queries.len(), || {
        for skin in black_box(&runtime_queries) {
            black_box(runtime.get(&style, skin).unwrap());
        }
    });

    let durations: Vec<f32> = (0..32)
        .map(|i| if i % 3 == 0 { 0.1 } else { 0.045 })
        .collect();
    let timing = SpriteFrameTiming::new(durations.len(), &durations);
    let clocks: Vec<_> = (0..4096).map(|i| i as f32 * (1.0 / 240.0)).collect();
    measure("weighted_animation", 240, clocks.len(), || {
        for &clock in black_box(&clocks) {
            black_box(deadsync_noteskin::sprite_frame_index_with_timing(
                durations.len(),
                AnimationRate::FramesPerSecond(20.0),
                Some(&durations),
                Some(timing),
                clock,
                0.0,
            ));
        }
    });

    let colors: Vec<_> = (0..32)
        .map(|index| [index as f32 / 32.0, 0.25, 0.5, 1.0])
        .collect();
    measure("mine_key", 100_000, 1, || {
        black_box(mine::mine_gradient_texture_key(black_box(&colors)));
    });

    for ((game, skin), data) in skins.into_iter().zip(&data) {
        measure(&format!("compile_{game}_{skin}"), 5, 1, || {
            let bundle = compiler::compile_data(game, black_box(data), "benchmark", "").unwrap();
            black_box(bundle);
        });
    }

    let cache = temp_dir::Directory::new("noteskin-measure");
    compiler::ensure_compiled(&cache.0, skins[0].0, &data[0]).unwrap();
    measure("decode_compiled_cel", 30, 1, || {
        black_box(compiler::load_compiled(&cache.0, skins[0].0, black_box(&data[0])).unwrap());
    });
}
