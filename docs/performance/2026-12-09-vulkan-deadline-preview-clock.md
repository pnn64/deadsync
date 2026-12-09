# 2026-12-09 — Vulkan deadline preview, calibrated display clock

Third independent preview pass, following
[rust-maximum-performance.md](../../rust-maximum-performance.md) and the
[presentation-path experiment](2026-12-09-vulkan-deadline-preview-presentation.md).
Production rendering, audio, input and judgments are unchanged.

## Contract and baseline

- Objective: correlate actual driver-reported display-stage times with the
  native audio/input host clock, predict future fixed-refresh display phase,
  and expose an uncertainty-aware scene sampling time without moving the
  music clock or silently inventing missing display timestamps.
- Exact previous preview source and release binary preserved under
  `target/vulkan-preview-phase3/phase2-source` and `baseline.exe`
  (SHA-256 `b21d0caa99f71760b947f1a8235f3568423973a5b4236ad664abf3e9adac3464`).
  Same hardware and profile as prior passes: GTX 1650 SUPER, NVIDIA 610.88,
  Xeon E5-2696 v4, Windows x64, rustc 1.100.0 release/LTO.
- 960x540, 1,000 moving textured quads, MAILBOX, one GPU slot, three WSI
  images, 240 Hz, 800 us spin and wait budget, 240 warmup attempts.
  The visible A/B uses the explicit non-activating topmost diagnostic and
  the same feedback interval (8 attempts); no validation/GPU queries.
  Window visibility does not guarantee feedback coverage.
- User-selectable calibrated scheduling is separate from the preferred fast
  uninstrumented path. The workload uses a synthetic constant-rate audio
  mapping. Real gameplay audio and external display measurements are still
  required before any default/integration decision.

## Clock correlation

Uses
[VK_KHR_calibrated_timestamps](https://docs.vulkan.org/refpages/latest/refpages/source/vkGetCalibratedTimestampsKHR.html)
and stage-local calibration only after checking the physical-device
calibratable domains and the actual swapchain domain and stage. Calibrate
queue-end and first-pixel-out independently; on this driver they have very
different raw epochs. Native host QPC is converted with the same integer
ratio as the existing audio/input clock. The query's host value must be
consistent with actual native reads surrounding the call. Linux x64 has a
CLOCK_MONOTONIC bridge; unsupported configurations retain fixed cadence.

The developer-side `clock-check` tool compared 100,000 preview native host
samples against bracketed `deadlib_os::host_time::now_nanos()` readings:
**zero mismatches**, maximum bracket 28 us, native QPC resolution 100 ns.
No dependency was added to the preview crate. The calibrated first-pixel-out
samples typically reported 1–17 ns driver maximum deviation on this
hardware. That number is not a physical display accuracy claim: the
estimate also includes native quantization, Instant bridging where relevant,
and an assumed 1,000 ppm extrapolation envelope with short validity windows.
In the final trials the mapped-event uncertainty was generally below 104 us.

## Correcting a previously unmeasured two-refresh delay

The first naive phase-aware experiment (1,800 attempts) obtained 125
matched actual display events. Merely targeting the earliest expected
refresh predicted every one too early. Rounded residuals:
119 at **two extra refreshes**, five at three, one at four. After subtracting
those whole cycles, the observed residuals ranged from -30 us to +14.9 us.
Queue-end to first-pixel-out median was 8.808 ms in that trial.

We now learn the whole-refresh pipeline delay per present ID. A fixed
256-entry pending ring retains the intended earliest refresh, and a bounded
32-observation history requires at least eight observations, at least 80%
modal agreement and three recent agreeing observations before projecting
scene time. The estimator invalidates across surface/domain/phase changes,
ages out on missing feedback, and does not treat absent/zero stage times as
drops. Test runs in a different effective presentation state learned zero
extra cycles instead of two, demonstrating why hardcoding a queue depth
would be incorrect.

The scheduler slews only the render cadence (100 us maximum phase correction
per frame), retains absolute tick counting, and chooses a sufficiently
early draw deadline. It projects the scene using a caller-supplied audio
mapping only with reliable calibrated phase AND learned pipeline delay.
It never modifies the audio mapping or gameplay judgments.

## Visible 240 Hz A/B

Each candidate trial has 2,400/2,400 accepted requests. The older baseline
trial has 3,000/3,000 accepted requests. The display interval percentiles
are calculated from consecutive **reported first-pixel-out** timestamps,
not necessarily every refresh. Coverage is provided so sparse or occluded
feedback cannot be mistaken for proof of display smoothness.

| Trial | Reported pixel timestamps | Missed CPU ticks | Display interval p99 (ms) | p99.9 (ms) | max (ms) |
| --- | ---: | ---: | ---: | ---: | ---: |
| Phase 2 fixed baseline | 2842/3000 | 0 | 8.344 | 20.837 | 33.339 |
| Calibrated fixed 1 | 2221/2400 | 1 | 12.502 | 29.170 | 33.336 |
| Phase aware 1 ms lead | 2170/2400 | 0 | 8.363 | 8.431 | 12.495 |
| Phase aware 2 ms lead | 2368/2400 | 1 | 8.334 | 8.338 | 12.501 |
| Calibrated fixed 2 | 2398/2400 | 0 | 4.168 | 4.169 | 8.335 |
| Phase aware 1 ms lead repeat | 2143/2400 | 1 | 8.364 | 8.439 | 12.521 |
| Final phase aware 2 ms lead | 2390/2400 | 0 | 4.210 | 8.347 | 8.388 |
| Final calibrated fixed | 2307/2400 | 0 | 8.335 | 8.357 | 12.503 |
| Final phase aware 2 ms lead repeat | 2369/2400 | 1 | 8.327 | 8.377 | 12.564 |

Fixed cadence sometimes already aligns extremely well (fixed trial 2).
The phase-aware trials show promising coverage and much smaller tails
than the initial poor fixed trials, but do not establish a universally
better physical interval distribution. Do not claim zero display stutter.

## Predicting when a specific frame appears

Prediction accuracy is measured against a driver-reported first-pixel-out
timestamp mapped to the host clock using separately calibrated clock
samples, joined by present ID. Only actually observed matches are counted.
No first-pixel-visible timestamps were available on this surface; these
numbers are not independent physical photon measurements.

| Trial | Projected scene frames | Matched actual display events | Error p50 (us) | p99 (us) | p99.9 (us) | max (us) |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Learned, 1 ms lead | 1759 | 1603 | 10.0 | 4168.8 | 4236.8 | 4251.6 |
| Learned, 1 ms lead repeat | 1687 | 1541 | 12.2 | 4190.3 | 4282.6 | 8326.1 |
| Learned, 2 ms lead | 2396 | 2364 | 0.5 | 3.5 | 5.0 | 5.4 |
| Final 2 ms lead | 2398 | 2388 | 3.7 | 53.9 | 78.6 | 84.0 |
| Final 2 ms lead repeat | 2389 | 2358 | 3.9 | 56.4 | 4142.2 | 8394.8 |

Across all three 2 ms trials, 7,110 matched predictions, **7,107 within
100 us** (99.958%). Combined absolute error p50/p95/p99/p99.9/max:
1.3/32.2/51.1/79.3/8,394.8 us. The first 2 ms trial predates the final
native-resolution allowance, which adds 100 ns to the uncertainty budget
but does not alter the intended phase materially. The three outliers
in the final repeat are real multi-refresh delays, not errors to hide.
That is why learned scheduling remains experimental, with a 2 ms default
lead *only when explicitly enabled*. At 1 ms, occasional presentation
deadline misses and changing pipeline depth make it much less reliable.

All trials had zero Rust allocations in the measured loop. Periodic
dual-stage calibration (100 ms) took at most 22.2 us in the final 2 ms
trials, excluding the separate timing feedback query. Both queries are
deferred if the next tick has insufficient slack.

## Uninstrumented default remains fast

6,000 attempts, hidden HWND, 240 Hz, no feedback/calibration. Final
comparison without CSV tracing:

| Version | Accepted | Missed CPU ticks | Draw p50 (ms) | p99 (ms) | p99.9 (ms) | max (ms) |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Phase 2 | 6000/6000 | 0 | 0.126 | 0.227 | 0.391 | 0.711 |
| Phase 3 | 6000/6000 | 1 | 0.124 | 0.204 | 0.279 | 0.452 |

Other traced 6,000-attempt runs differed slightly in either direction
(0.129–0.131 ms median). No demonstrated rendering-path regression; the
single miss in the final candidate coincided with a 4.589 ms CPU wake
lateness, not a long renderer call. Default rendering makes no extra
calibration/feedback calls.

## Correctness and portability

- New pure tests for tick-preserving phase slew, signed audio projection
  and expiration, host/Instant bridge, stale/incompatible/VRR rejection,
  generation changes, and presentation lag learning/invalidation. All 12
  release tests pass; Clippy clean with warnings denied.
- 200 Hz on the 240 Hz surface with no usable pixel feedback: zero
  projected frames, all 240 accepted, pixel and swapchain lifecycle tests
  passed. Pure tests separately cover rejecting an incompatible rate with
  valid observations.
- Final full fixed 1,000-sprite capture through production Vulkan and the
  default preview: identical 2,073,600 RGBA bytes, SHA-256
  `e51e70f23f0b889e2c7148d33059ec5431b06f8d004575e959a59e66aa109551`.
- Actual Windows x86 calibration/capture passed. Linux x64 WSLg llvmpipe
  falls back when the modern timing extension is unavailable and passes
  capture/lifecycle. Installed older validation layer validates the
  legacy fallback; modern extension runtime checked but not layer
  validated.
- ABI regenerated from pinned Vulkan-Headers v1.4.341: 113
  structures/unions and 800 field offsets Windows x86/x64, 114/805
  Linux x64, deterministic byte-identical regeneration.
- No new Cargo dependencies or production renderer changes.

Reproduce using the [preview README](../../crates/deadlib-render-backend-vulkan-preview/README.md).
Raw measured logs and host/display CSVs are under
`target/vulkan-preview-phase3`.
