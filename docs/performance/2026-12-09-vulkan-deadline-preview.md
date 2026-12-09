# 2026-12-09 — Vulkan deadline preview

New experimental renderer beside the existing native Vulkan path, following
[rust-maximum-performance.md](../../rust-maximum-performance.md).
Primary objective: fewer frame deadline misses and lower long-tail latency,
not just higher uncapped request throughput. The current production renderer
is unchanged and the preview is not linked into the game.

## Contract and setup

- Baseline: current native Vulkan application-facing renderer at
  `ba26e7bef` (the existing WGPU-derived implementation).
- Hardware: GeForce GTX 1650 SUPER, NVIDIA 610.88, Xeon E5-2696 v4 @ 2.20 GHz,
  Windows x64, rustc 1.100.0 (0ef1bc386), workspace release optimization
  (opt-level 3, LTO, panic abort).
- A/B tool: the same hidden native HWND class, 960x540, MAILBOX, 64x64 RGBA
  texture with nearest filtering, 1,000 moving axis-aligned quads, one
  ordered alpha blend run. The preview's 48-byte instance records are
  converted to the baseline's general-purpose records before timed draw.
  Fixed scene capture SHA-256, **both renderers**:
  `e51e70f23f0b889e2c7148d33059ec5431b06f8d004575e959a59e66aa109551`.
  All 2,073,600 RGBA bytes matched. This constrains the comparison to the
  implemented sprite subset, not full engine parity.
- 120 warmup attempts (plus explicit warmup completion); 3,000 measured
  attempts per A/B run, release, no capture, no validation, no GPU timestamp
  queries. Alternated baseline/variants. 240 Hz cadence with a 300 us
  final spin and 800 us maximum acquisition-wait budget in the preview.
  Uncapped throughput includes scene generation; draw percentiles exclude
  conversion/scene generation. Not a controlled real-time OS workload.
- Native WSI used two images and timeline completion. Initial preview
  used its automatic image count (three images for one/two slots,
  four for three slots); this is a design comparison, not a controlled
  isolation of the image count. Additional fixed-image-count runs below.
- All timings of "accepted intervals" are CPU return-to-return times,
  not display scanout times. WSI MAILBOX may replace accepted frames.

## First A/B results

Uncapped synthetic workload (3,000/3,000 accepted per run):

| Renderer | Requests/s | Draw p50 (ms) | p99 (ms) | p99.9 (ms) | max (ms) |
| --- | ---: | ---: | ---: | ---: | ---: |
| Existing native, run 1 | 1349.31 | 0.683 | 1.015 | 1.826 | 2.022 |
| Preview, 1 slot | 1478.72 | 0.624 | 1.011 | 1.465 | 1.799 |
| Preview, 2 slots, run 1 | 1392.61 | 0.642 | 1.152 | 1.866 | 2.995 |
| Preview, 3 slots | 1310.68 | 0.692 | 1.110 | 1.427 | 1.977 |
| Existing native, run 2 | 1231.80 | 0.723 | 1.176 | 1.836 | 2.243 |
| Preview, 2 slots, run 2 | 1420.65 | 0.637 | 1.090 | 1.624 | 2.192 |

The first two-slot preview runs average 1,407 requests/s versus 1,291
for the baseline (~9.0% higher). This does **not** imply 9% more physical
frames displayed or faster full-feature engine rendering. More frame slots
did not monotonically improve the measured workload.

240 Hz workload (4.167 ms cadence, all 3,000 attempted requests accepted;
missed ticks count additional skipped scheduled ticks):

| Renderer | Missed ticks | Draw p50 (ms) | Draw p99 (ms) | Draw p99.9 (ms) | Draw max (ms) | Accepted interval max (ms) |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Existing native, run 1 | 2 | 0.744 | 1.232 | 2.547 | 4.716 | 8.174 |
| Preview, 1 slot | 0 | 0.698 | 1.159 | 1.913 | 2.466 | 5.854 |
| Preview, 2 slots, run 1 | 0 | 0.712 | 1.195 | 1.829 | 2.033 | 5.935 |
| Preview, 3 slots | 1 | 0.726 | 1.365 | 2.715 | 4.204 | 6.737 |
| Existing native, run 2 | 4 | 0.749 | 1.497 | 3.825 | 10.244 | 13.524 |
| Preview, 2 slots, run 2 | 5 | 0.693 | 1.738 | 3.890 | 15.333 | 18.866 |

The hot path is cheaper at the median. The paced result is **not an
unqualified improvement**: the second two-slot run has a 15.333 ms draw
(the present call alone took 15.276 ms). The baseline also has a 10.244 ms
draw, 10.099 ms of it in present. The measured bottleneck at the tails is
the platform/driver presentation call, not application command recording,
buffer allocation or upload. A bounded pre-acquire wait is not a guarantee
that vkQueuePresentKHR cannot block.

## Fixed image counts and 12,000-frame diagnostic run

A second interleaved 240 Hz experiment allows explicit WSI image counts,
with upload capacity pre-touched on initialization. All 3,000 attempts
were accepted each time.

| Renderer | WSI images | Missed ticks | Draw p50 (ms) | Draw p99 (ms) | Draw p99.9 (ms) | Draw max (ms) |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Existing native, run 3 | 2 | 2 | 0.769 | 2.092 | 3.871 | 6.329 |
| Preview, 1 slot | 2 | 2 | 0.683 | 1.252 | 2.251 | 8.177 |
| Preview, 1 slot, run 1 | 3 | 0 | 0.688 | 1.358 | 2.389 | 2.696 |
| Preview, 2 slots | 2 | 1 | 0.739 | 1.400 | 2.952 | 5.908 |
| Existing native, run 4 | 2 | 3 | 0.772 | 1.392 | 3.768 | 6.485 |
| Preview, 1 slot, run 2 | 3 | 4 | 0.680 | 1.569 | 4.017 | 10.160 |

The one-slot mode is the default starting configuration for the preview:
it permits less GPU backlog and had the best uncapped throughput and
median draw costs on this workload. It is not proven to have universally
better tails. The two-slot option remains available for weaker or busier GPUs.

A separate 12,000-attempt (~50 seconds) allocation/GPU timing run used one
slot, three images, 240 Hz, 1,000 quads, GPU timestamps, no validation,
no capture, and a larger 800 us final spin budget:

| Metric | Result |
| --- | ---: |
| WSI requests accepted | 12,000/12,000 |
| Accepted requests/s | 239.96 |
| Missed cadence ticks | 2 |
| Deferred requests / rebuilds / suboptimal | 0 / 0 / 0 |
| Rust allocations/reallocations | 0 |
| Draw p50 / p99 / p99.9 / max | 0.697 / 1.440 / 2.806 / 6.397 ms |
| GPU command span p50 / p99 / max | 0.048 / 0.050 / 0.055 ms |
| Acquire p99 / max | 0.003 / 0.133 ms |
| Present p99 / max | 1.348 / 6.334 ms |
| Wake lateness p99 / max | 0.015 / 1.454 ms |
| Accepted interval p99 / max | 4.776 / 9.337 ms |

The larger spin budget reduced measured CPU wake lateness substantially,
at a potential CPU/power cost. GPU command time is far below the 4.167 ms
period in this scene; the rare multi-millisecond spikes remain in
presentation. This is useful evidence for targeting WSI/driver scheduling
rather than further shader micro-optimization. It is not zero missed
deadlines, not scanout evidence, and not an hours-long gameplay test.
## Correctness and portability

- No Cargo dependencies, including build or test dependencies
  (`cargo tree --locked --offline -p deadlib-render-backend-vulkan-preview -e all`).
- SDK shader validation: Vulkan 1.0 SPIR-V. Generated declarations checked
  against native C SDK headers: 91 structures/unions and 709 field offsets
  on Windows x64 and x86, 92 structures/unions and 714 field offsets on
  Linux x64.
- Windows x64 real NVIDIA GPU run: Khronos validation with synchronization
  validation requested, capture and GPU timestamps, 3 slots/4 images then
  2 slots/2 images. Passed clear, atlas UV, alpha order, suspend/recreate,
  empty draw and expired capture checks. No validation errors. Capture
  hash FNV-1a `e1bab7084d881925`. Final FIFO (60 Hz) and IMMEDIATE
  (240 Hz) validation/capture/lifecycle runs passed too.
- Windows x86 actual run: same checks/hash on the NVIDIA driver, 120/120
  accepted, zero allocations, no missed ticks. The x86 validation layer
  was not installed; this run used no validation.
- Linux x64 WSLg/Xlib runtime: compiled and ran, software llvmpipe
  (not a discrete GPU performance comparison); 120/120 accepted at 60 Hz,
  zero missed ticks or Rust allocations, passed the same pixel/lifecycle
  checks (capture hash differs due to the driver).
- Release unit tests (absolute rational cadence, skipped ticks, GPU timestamp
  wraparound), Clippy with warnings denied, x86 Windows and x64 Linux all-target
  compile checks. The architecture tests confirm the preview remains
  dependency-free and the existing public Vulkan choice is unchanged.
  Regeneration produced identical Vulkan ABI source. The production
  application remains unmodified.

## Reproduction

See the [preview README](../../crates/deadlib-render-backend-vulkan-preview/README.md).
The raw local run logs are under `target/vulkan-preview-ab`.
