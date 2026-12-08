# Software raster worker comparison

The reference is the Rayon scheduler in `f2c50ccbb`. The patch exposes its
existing `install / par_chunks_mut / zip / enumerate / map / reduce` path
through the same private interface as the native raster workers. It does
not change Rayon's scheduling, thread count or raster code.

Run the candidate from the repository root:

```sh
cargo test --locked --release -p deadlib-render-backend-software --lib worker_pool_raster_benchmark -- --ignored --nocapture --test-threads=1
```

To run the original scheduler, create a separate worktree and apply the
reference patch. From the candidate repository in a POSIX shell:

```sh
repo="$(pwd)"
baseline="$repo/../deadsync-rayon-reference"
git worktree add --detach "$baseline" f2c50ccbb
git -C "$baseline" apply --unidiff-zero "$repo/tools/software-worker-reference/rayon-baseline.patch"
cp "$repo/crates/deadlib-render-backend-software/src/worker_pool_performance.rs" \
   "$baseline/crates/deadlib-render-backend-software/src/"
cd "$baseline"
cargo test --locked --release -p deadlib-render-backend-software --lib worker_pool_raster_benchmark -- --ignored --nocapture --test-threads=1
```

Use the same compiler and release profile, run the two already-built test
binaries alternately without concurrent builds or other benchmarks, and
compare the checksums. Each case warms eight frames and measures seven
samples (each at least 60 ms and four frames); the timer includes real
object/triangle preparation, stripe binning, clearing, rasterization and
worker scheduling/joining. Window-system presentation is excluded.
Pool initialization is timed separately. `DEADSYNC_WORKER_SAMPLES` changes
the sample count. Cases requiring more logical CPUs than available are
skipped.

## Measured results

Intel Xeon E5-2696 v4, 22 physical cores / 44 logical CPUs. Windows x64
(Rust 1.100.0) and Debian WSL x64 (Rust 1.100.1), optimized workspace
release profile. Values in microseconds per raster pass are medians of
the per-run sample medians (four Rayon and three native runs on Windows,
two runs per implementation on WSL). Speedups greater than 1 favor the
native pool. All pixel/vertex checksums matched in every measured case.

| Workload | Resolution | Workers | Windows Rayon | Windows native | Speedup | WSL Rayon | WSL native | Speedup |
|---|---|---:|---:|---:|---:|---:|---:|---:|
| Sparse | 320x65 | 2 | 11.52 | 3.84 | 3.00x | 99.88 | 16.51 | 6.05x |
| Sparse | 640x480 | 4 | 59.43 | 37.58 | 1.58x | 436.46 | 98.95 | 4.41x |
| Sparse | 1280x720 | 8 | 111.41 | 80.88 | 1.38x | 1327.18 | 226.08 | 5.87x |
| Sparse | 1920x1080 | 16 | 261.05 | 146.18 | 1.79x | 2750.90 | 473.74 | 5.81x |
| Sparse | 1920x1080 | 44 | 560.54 | 132.66 | 4.23x | 3319.36 | 1072.49 | 3.09x |
| Notes | 1280x720 | 4 | 2521.66 | 2419.00 | 1.04x | 2865.12 | 2621.57 | 1.09x |
| Notes | 1920x1080 | 8 | 3042.62 | 2916.60 | 1.04x | 4268.36 | 3187.41 | 1.34x |
| Notes | 1920x1080 | 22 | 1727.01 | 1547.32 | 1.12x | 3711.70 | 2058.46 | 1.80x |
| Notes | 1920x1080 | 44 | 1618.38 | 1254.72 | 1.29x | 4285.69 | 2062.89 | 2.08x |
| Uneven | 1920x1080 | 8 | 3942.85 | 3759.96 | 1.05x | 4806.55 | 4002.27 | 1.20x |
| Uneven | 1920x1080 | 44 | 3018.02 | 2071.18 | 1.46x | 4667.36 | 2758.74 | 1.69x |
| Mixed | 1920x1080 | 4 | 25139.01 | 24730.25 | 1.02x | 24449.81 | 23703.58 | 1.03x |
| Mixed | 1920x1080 | 16 | 8208.23 | 7200.57 | 1.14x | 9125.44 | 7972.65 | 1.14x |
| Mixed | 3840x2160 | 22 | 24093.12 | 23175.10 | 1.04x | 27312.82 | 25454.33 | 1.07x |
| Mixed | 3840x2160 | 44 | 19758.90 | 19572.50 | 1.01x | 22806.49 | 20563.10 | 1.11x |

Unweighted geometric mean speedup: **1.39x Windows, 2.04x WSL**. The
compute-bound mixed cases with small differences should be considered
ties within measurement variation, not guaranteed gains. The substantial
improvement is in scheduling-bound passes; the native pool lets the
submitter participate and withdraws unclaimed jobs rather than waiting
for late worker wakeups. A second version adding extra atomic checks to
avoid speculative wakeups was measured on Windows but not retained:
it did not improve this workload consistently.

The benchmark reports best/worst sample-average times as well as median
time, not single-frame latency percentiles. These are CPU raster results,
not whole-game FPS or presentation-latency claims.

Rayon and rayon-core are absent from the main workspace lockfile,
including dev-dependencies. The independent JPEG comparison benchmark
has its own workspace and lockfile and intentionally retains Rayon
through the external `jpeg-decoder` reference implementation.

For exact output parity, run the non-ignored
`worker_pool_raster_matches_serial_stripes` test, which compares pixels,
depth and submitted vertex counts on different odd-sized framebuffers,
including successive frames and several worker counts. The worker unit
tests cover unequal chunk tails, repeated submissions, saturation,
background and submitter panics, and recreation. The stripe integration
test also checks that warmed submissions do not allocate on the caller.
