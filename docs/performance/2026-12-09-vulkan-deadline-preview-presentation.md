# 2026-12-09 — Vulkan deadline preview, presentation pass

Following [rust-maximum-performance.md](../../rust-maximum-performance.md)
and the [first preview experiment](2026-12-09-vulkan-deadline-preview.md).
The production Vulkan renderer is untouched. This pass targets the
previously identified WSI/driver present bottleneck, not shader speed.

## Reproducible baseline

- Exact first-preview source snapshot and binary preserved locally in
  `target/vulkan-preview-phase2/phase1-source` and `baseline.exe`
  (SHA-256 `3fb37d2c9f474fa978cf5fc12c2ef6a11e6559b009ee8e2e3116973d49285740`).
  Workspace HEAD at start: `46284fa0deab9c6f6f823c8b84b1c4185846dd2a`.
- NVIDIA GeForce GTX 1650 SUPER, driver 610.88, Vulkan 1.4.341,
  Xeon E5-2696 v4, Windows x64, rustc 1.100.0 release/LTO.
- Same 960x540, 1,000 textured alpha-blended animated quads, MAILBOX,
  one GPU slot, three WSI images. Hidden native HWND. 240 warmup attempts,
  3,000 measured attempts per trial. 240 Hz with 800 us final spin and
  800 us wait budget, then uncapped. No validation/GPU timestamp queries.
  Two baseline and two modern/feedback runs interleaved with alternatives.
- CPU draw duration includes slot/acquire/submit/present; accepted rate
  includes scene generation and any feedback collection. Feedback is
  reported separately. Uncapped attempts may defer on the finite wait
  budget; count **accepted requests per second**, not loop iterations.
  Hidden requests do not establish physical scanout throughput.
- The installed driver reported VK_EXT_present_timing revision 3,
  VK_KHR_present_id2 and VK_KHR_calibrated_timestamps. Runtime surface
  capabilities: queue operations end and first pixel out, relative
  scheduling supported, absolute scheduling unavailable for this surface.
  The code follows the
  [presentation timing extension](https://docs.vulkan.org/refpages/latest/refpages/source/VK_EXT_present_timing.html)
  and checks capabilities instead of assuming all drivers support it.

## Paced A/B: 240 Hz, hidden window

All 3,000 measured attempts accepted in each row. Times in ms.

| Path | Missed ticks | Draw p50 | Draw p99 | Draw p99.9 | Draw max | Present p50 | Accepted interval p99 |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| Phase 1 baseline, run 1 | 0 | 0.678 | 1.227 | 2.817 | 4.025 | 0.606 | 4.672 |
| Phase 2 legacy | 1 | 0.699 | 1.238 | 3.030 | 4.161 | 0.626 | 4.726 |
| Modern, no feedback, run 1 | 0 | 0.126 | 0.270 | 0.367 | 0.413 | 0.048 | 4.327 |
| Modern + feedback, run 1 | 1 | 0.256 | 0.769 | 1.959 | 5.306 | 0.156 | 4.610 |
| Legacy separate queue | 2 | 0.912 | 1.389 | 2.532 | 5.862 | 0.836 | 4.641 |
| Modern separate queue | 0 | 0.142 | 0.232 | 0.289 | 0.421 | 0.066 | 4.268 |
| Phase 1 baseline, run 2 | 1 | 0.688 | 1.240 | 2.266 | 5.543 | 0.617 | 4.680 |
| Modern, no feedback, run 2 | 0 | 0.124 | 0.271 | 0.361 | 0.660 | 0.047 | 4.323 |
| Modern + feedback, run 2 | 0 | 0.245 | 0.782 | 1.963 | 3.715 | 0.150 | 4.772 |

Explicitly enabling the modern swapchain flags without collecting timings
reduces median draw time by ~82%, present median by ~92%, and p99.9 draw by
~84–87% in the repeated 240 Hz trials. This is a real driver-path change:
the renderer still submits the identical commands, without target-time
requests. The two-queue alternative improved some modern tails in one run
but was slower at the median and uncapped; the default is one queue.

The uninstrumented modern path is the preferred **preview** configuration
when the surface and device support it; older hardware uses the direct
legacy path. Performance on other supporting drivers is not yet proven.
The modern timing result query itself can take over a millisecond, so
collecting detailed presentation feedback is an explicit diagnostic mode.

## Uncapped A/B

| Path | Accepted / attempted | Accepted requests/s | Draw p99 (ms) |
| --- | ---: | ---: | ---: |
| Phase 1 baseline, run 1 | 3000/3000 | 1404.53 | 1.104 |
| Phase 2 legacy | 3000/3000 | 1406.15 | 1.060 |
| Modern, no feedback, run 1 | 2790/3000 | 2676.27 | 0.940 |
| Modern + feedback, run 1 | 2866/3000 | 1734.69 | 1.416 |
| Legacy separate queue | 3000/3000 | 1213.73 | 1.232 |
| Modern separate queue | 2737/3000 | 2406.11 | 1.078 |
| Phase 1 baseline, run 2 | 3000/3000 | 1450.85 | 1.001 |
| Modern, no feedback, run 2 | 2802/3000 | 2720.97 | 0.901 |
| Modern + feedback, run 2 | 2780/3000 | 1582.66 | 1.640 |

Modern uninstrumented accepted throughput is ~89% higher than the
first preview averaged over these trials; its uncapped deferred attempts
are explicitly counted (208–210 of 3,000). This is not a claim that the
display shows 2,700 different images per second. The same 240 Hz paced
trials had no deferred attempts.

## Longer final default-path test

12,000 measured attempts (50 seconds), 240 Hz, same 1,000-sprite workload,
one queue/slot, three images, modern presentation enabled but no timing
queries, optional preallocated host trace enabled:

| Metric | Result |
| --- | ---: |
| Accepted / attempted | 12,000/12,000 |
| Accepted requests/s | 240.00 |
| Missed ticks / deferred requests / rebuilds | 0 / 0 / 0 |
| Rust allocations/reallocations | 0 |
| Draw p50 / p99 / p99.9 / max | 0.126 / 0.253 / 0.320 / 0.504 ms |
| Present p50 / p99 / max | 0.047 / 0.117 / 0.273 ms |
| Accepted interval p99 / p99.9 / max | 4.307 / 4.392 / 4.587 ms |
| CPU wake lateness p99 / max | 0.014 / 0.187 ms |

Zero missed *CPU cadence ticks* in this run, not a guarantee of zero
display stutter on arbitrary hardware or over hours of game play.
There were no GPU or display timing queries in this test; a separate
diagnostic pass measures display feedback.

Further topmost runs with 3,000 attempts and poll intervals 8/16 each
accepted every request and missed one tick; only 23/25 first-pixel-out
timestamps were available respectively. Window visibility alone does not
guarantee actionable display feedback. The host trace attributed one miss
to consecutive 3.837 ms draw and 1.932 ms feedback poll costs; the other
occurred with a 3.903 ms wake-lateness excursion. A query guard now defers
a due feedback poll if there is less than the requested 1,200 us slack
plus the final spin budget before the next tick. A 1,200-attempt guarded
run deferred one poll, accepted all attempts with zero missed ticks, and
still allocated no Rust memory in the frame loop. The guard cannot
guarantee the duration of arbitrary driver calls.
## Actual display-engine measurements

A short unobscured, non-activating topmost 240 Hz Win32 test with feedback
enabled returned 1,200/1,200 measured records, of which 1,198 contained
driver-reported first-pixel-out timestamps. The reported period was
approximately 4.1672 ms (the 240 Hz monitor). Intervals between reported
first pixels: p50 4.1672 ms, p95 4.1678 ms, p99 4.1699 ms;
p99.9 20.8253 ms and worst 33.3501 ms. The caller missed 12 cadence
ticks in that run, so the remaining outliers are real and must not be
concealed by average FPS. No first-pixel-visible timestamps were available.

The same test in an occluded/non-topmost window had only 2 first-pixel-out
timestamps out of 1,180 measured feedback records. This demonstrates why
hidden-window CPU performance alone cannot prove display smoothness.

The returned clock was present-stage-local: intervals can be compared
only within the same stage, swapchain generation and domain ID. No
pseudo-latency is calculated from two independent clocks. Calibration to
the host/audio clock and external scanout measurement remain next steps.

Relative FIFO duration requests worked (all 303 requested/scheduled in
the capture/lifecycle trial, zero schedule skips). One 240-attempt trial
missed five cadence ticks, with a 4.146 ms present call and 4.049 ms feedback
poll. Relative scheduling therefore stays opt-in, not a claimed
improvement in steady-state frame pacing.

## Bounded feedback, correctness and compatibility

- Queue-full stress: 500/500 accepted, zero missed ticks with a poll
  interval of 1,000. Requested/received 128 records, skipped 372
  measurements, no frame loss attributable to telemetry and zero Rust
  allocations during the loop. The renderer does not call a blocking
  wait-for-present to collect timestamps.
- Startup, capture/ordered alpha blend, suspend, swapchain recreation,
  empty draw and capture expiry passed on modern and relative paths;
  fixed FNV-1a pixel hash `e1bab7084d881925` matches phase 1.
  Final full 1,000-sprite fixed-scene capture through the existing Vulkan
  renderer and new default modern path also matched all 2,073,600 bytes
  (SHA-256 `e51e70f23f0b889e2c7148d33059ec5431b06f8d004575e959a59e66aa109551`).
- Windows x86 runtime with modern feedback passed identical pixel/lifecycle
  checks. Linux Xlib WSLg llvmpipe with feedback requested fell back to
  the original path and passed capture/lifecycle.
- Legacy fallback tested with installed Khronos 1.4.309 synchronization
  validation. The modern extension is newer than that validation layer,
  so modern runtime checks were not validation-layer checked. ABI
  regenerated from official Vulkan-Headers v1.4.341, checked against
  native C headers: 111 structures/unions and 792 field offsets on both
  Windows x86/x64, 112 structures/unions and 797 field offsets Linux x64.
  Re-generation is byte-identical. Five unit tests, Clippy with warnings
  denied, x86 Windows and x64 Linux all-target compile checks passed.
- The optional host/display CSV trace is written after timing (preallocated
  storage during the loop), with every attempt, present ID, missed tick
  count, wake, window, scene, draw, present and feedback poll duration.
- Still zero Cargo dependencies. No production backend/config/menu changes.

See the [preview README](../../crates/deadlib-render-backend-vulkan-preview/README.md)
for reproduction commands; raw logs live under `target/vulkan-preview-phase2`.
