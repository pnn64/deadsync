# Native WGPU synchronous executor

`deadlib-render-backend-wgpu` replaces its three `pollster::block_on`
call sites (adapter request, device request, and texture-upload error-scope
pop) with a private, standard-library-only executor. No new crate or
external dependency is required. The executor caches its signal and waker
per thread when there are no externally retained wakers, coalesces wakes,
and initializes the thread handle only if it needs to park. It preserves
the former executor's second speculative poll before waiting; nested calls
and retained wakers have independent notification state. All WGPU error
scopes and error propagation remain in place.

## Release comparison

Baseline: `eef234b467fbb90c99c6aaef92548b90b3907116`, pollster 1.0.3,
WGPU 31.0.0. Both builds used Rust 1.100.0, Windows x86-64 MSVC, fat LTO,
release optimization, and the repository's static CRT configuration.
Hardware: Intel Xeon E5-2696 v4, NVIDIA GeForce GTX 1650 SUPER.
The executor microbenchmark pins the calling thread and worker to separate
logical CPUs and alternates 11 pairs. Changes below are median paired
elapsed-time ratios, not ratios of independently computed medians.

| Executor workload | Old median, ns | Native median, ns | Change | Faster pairs |
| --- | ---: | ---: | ---: | ---: |
| Immediately ready | 79.19 | 12.39 | -84.87% | 11/11 |
| Speculative retry | 95.95 | 12.53 | -87.35% | 11/11 |
| One self-wake | 103.61 | 21.85 | -79.03% | 11/11 |
| Eight self-wakes | 237.02 | 161.90 | -32.04% | 11/11 |
| Temporarily retained waker | 96.30 | 29.43 | -69.24% | 11/11 |
| Retained wakers preventing reuse | 194.49 | 113.55 | -40.66% | 11/11 |
| Cross-thread wake | 5079.79 | 4229.19 | -15.04% | 8/11 |

Three real WGPU error-scope pushes and pops on the same Vulkan device
took 801.43 ns versus 607.53 ns per iteration (-24.24%, 9/9 faster pairs).

The end-to-end renderer harness opens a hidden native window, calls the
actual backend initialization entry point, warms texture creation, then
times 5,000 2x2, 2,500 16x16, and 1,000 64x64 RGBA texture creations,
retaining each batch. It also checks invalid-texture validation and
successful recovery. The same harness is built against the original and
modified backend. The process is pinned to logical CPUs 8–15, with its
primary thread on CPU 8; pairs overlap neither Rust builds nor each other.

| Elapsed time change | Vulkan (7 pairs) | DX12 (10 pairs) | OpenGL (3 pairs) |
| --- | ---: | ---: | ---: |
| Renderer initialization | -1.31% | -2.05% | +0.74% |
| Texture creation/upload, 2x2 | -9.24% | -1.52% | -2.58% |
| Texture creation/upload, 16x16 | -10.98% | +1.02% | +1.50% |
| Texture creation/upload, 64x64 | -11.55% | +1.63% | -0.88% |
| Total timed texture work | -11.79% | -0.40% | -1.19% |
| Initialization + timed texture work | -5.04% | -0.44% | -0.98% |

All seven Vulkan pairs improved for each measured renderer metric. DX12
and OpenGL showed mixed per-size timings and near-equivalent aggregate
performance. An inlined candidate was rejected after DX12 upload timings
regressed; the selected non-inlined executor avoids expanding the texture
creation routine. As an additional control, interleaved texture creation,
upload, view creation and error-scope handling on a single WGPU device
improved by 1.35–2.12% on Vulkan and varied between -0.50% and +0.65% on
DX12 (seven pairs per size). These results support an improvement on the
primary Vulkan path and no established aggregate regression on DX12 or
OpenGL, not a claim that every individual driver timing improved. GPU
runtime measurements are specific to this machine. The executor is not
called during steady-state frame rendering.

## Verification and reproduction

- The executor tests cover ready and non-Unpin futures, `IntoFuture`, wake
  coalescing, the speculative retry, cross-thread wakes before and during
  parking, unrelated wakes, retained wakers, cache reuse, nesting, and panic.
- The WGPU library suite includes validation/recovery, actual GPU rendering,
  and surface/projection tests. The locked workspace dependency graph no
  longer contains pollster; the architecture test guards against its return.
- The executor was also compiled for i686 and ARM64 Windows, x86-64 and
  ARM64 Linux, ARM64 macOS, and x86-64 FreeBSD. These are compilation checks,
  not runtime performance measurements on those platforms.

The local measurement sources, executables, and raw logs are in
`target/pollster-ab`. Run from the repository root:

```powershell
target/pollster-ab/micro-build/release/pollster-executor-ab.exe 11
target/pollster-ab/backend-native.exe scope
target/pollster-ab/raw-device-ab.exe vulkan
target/pollster-ab/raw-device-ab.exe dx12
& target/pollster-ab/backend-ab-pinned.ps1 -Api vulkan -Pairs 7 -Prefix 'rerun-'
& target/pollster-ab/backend-ab-pinned.ps1 -Api dx12 -Pairs 10 -Prefix 'rerun-'
& target/pollster-ab/backend-ab-pinned.ps1 -Api gl -Pairs 3 -Prefix 'rerun-'
cargo test --locked --offline -p deadlib-render-backend-wgpu --lib -- --include-ignored --test-threads=1
cargo check --workspace --locked --offline
```
