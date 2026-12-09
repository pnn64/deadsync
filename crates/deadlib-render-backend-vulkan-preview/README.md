# Native Vulkan deadline preview

An **experimental** 2D renderer and presentation-policy crate. DeadSync offers
**Vulkan (Preview)** as an opt-in renderer using the modern presentation
negotiation in `interop` with the complete scene renderer from
`deadlib-render-backend-vulkan`. Standard Vulkan remains unchanged. Unsupported
drivers use the established Vulkan presentation path. The independent raw-Vulkan
renderer and its scanout-aware clock experiments remain standalone; they do not
replace the game renderer or change gameplay/audio timing.

Zero Cargo dependencies. The library dynamically loads the system Vulkan
loader and uses Vulkan 1.0 core plus the appropriate WSI and swapchain
extensions, optionally using newer presentation capabilities when supported.
The checked-in minimal ABI declarations and SPIR-V do not require
a Vulkan SDK, build script, shader compiler, or Python at build time.
A Vulkan-capable driver is still required at runtime.

## Try it

On Windows (Win32) or Linux (Xlib; the example links the system X11 library):

```powershell
cargo run --release --offline -p deadlib-render-backend-vulkan-preview --example rhythm_preview -- --visible --fps 240 --frames 14400 --slots 1 --images 3 --spin-us 800 --gpu-timing
```

The standalone window draws an original synthetic scrolling rhythm-game
workload: 1,000 animated textured and alpha-blended quads. The animation is
computed from time, not the number of displayed frames. Without
`--visible`, the example uses a hidden native window; this is a repeatable
CPU/GPU/WSI test, **not physical-display pacing evidence**.

The example accepts:

- `--fps 0` for uncapped requests, or a target from 1 to 1,000 Hz.
- `--slots 1|2|3` and `--images N` (zero chooses a bounded automatic
  image count based on the surface).
- `--mode mailbox|fifo|immediate` (unsupported choices fall back to FIFO).
- `--frames N --warmup N --sprites N --width N --height N`.
- `--legacy-present` disables the optional modern presentation path;
  `--modern-present` explicitly enables its capability-based preference.
- `--display-timing` requests asynchronous presentation-stage timing
  feedback (if supported); `--poll-every N` changes collection frequency.
  `--poll-slack-us N` (1,200 by default, plus the final spin budget)
  reserves time before the next scheduled tick; late diagnostic polls
  are deferred and counted. The query itself is not hard time-bounded.
- `--calibrate-display` periodically correlates presentation-stage clocks
  with the native host clock while retaining fixed render cadence.
- `--scanout-aware` additionally enables experimental phase slewing and
  projected scene time when calibration, display phase, and actual pipeline
  latency are trustworthy. It implies `--calibrate-display`.
  `--phase-lead-us` defaults to 2,000; `--phase-slew-us` defaults to 100.
  `--calibration-ms` defaults to 100; `--max-calibration-error-us` to 250.
- `--display-duration-us N --mode fifo` experimentally requests a minimum
  display duration, only when the extension and surface support it.
- `--separate-present-queue` tries a second queue in the graphics family
  when available; not selected by default.
- `--topmost` is an explicit Win32 diagnostic option to keep the preview
  unobscured without taking keyboard focus; do not confuse hidden/occluded
  presentation requests with actual display updates.
- `--trace path.csv` reserves host-frame trace storage before the loop and
  writes host CSV and corresponding `path.display.csv` after measurement.
- `--budget-us N` for the wait budget relative to the scheduled tick;
  `--spin-us N` controls the final high-resolution busy wait (800 us by
  default in the demo; tune against CPU/power cost).
- `--gpu-timing` enables optional, nonblocking GPU timestamp readback on
  queue families that support it.
- `--capture` checks clear, UV sampling, ordered alpha blending, empty
  draws, suspend/resume, swapchain reconstruction and capture lifetime
  before timing. `--validation` requires the installed Khronos validation
  layer; use it for correctness, not throughput.

The report exposes all missed cadence ticks, deferred requests by reason,
any rebuilds and suboptimal results, Rust allocations/reallocations and
p50/p95/p99/p99.9/max timings. “Accepted” means the WSI accepted a present
request, not that a frame was scanned out.

## Design: predictable latency before maximum average FPS

| Decision | Reason |
| --- | --- |
| Vulkan 1.0 baseline + optional modern WSI path | Avoid requiring modern GPU features; use ordinary binary semaphores and fences available on older Vulkan drivers. |
| One graphics/present queue, renderer-thread ownership | No cross-thread locks, queue-family ownership transfers, or unbounded producer queues in the initial renderer. |
| One to three bounded GPU frame slots | A caller can choose minimum latency (one slot, the default) or CPU/GPU overlap (two) without a continually growing queue. WSI images are configured separately. |
| One persistent mapped instance/indirect buffer per slot | Full capacity touched at initialization. The CPU writes a contiguous 48-byte sprite record and a 16-byte indirect draw header; no per-frame buffer creation, remapping, growth, or reallocation. |
| Immutable command buffers per slot and image | Pipeline/descriptor/vertex bindings, render pass, and one indirect draw are pre-recorded. No steady-state command pool resets or application-side command encoding. |
| One device-local immutable RGBA atlas | One descriptor set, no changing texture handles per quad, no sort that would destroy painter order, one graphics pass and one batched draw. No per-frame staging upload of the atlas. |
| Per-frame-slot acquire semaphore and fence; per-image render-finished semaphore | Upload data and acquire semaphore are reused only after the slot submission completes; present semaphore is reused only after reacquiring the same WSI image. |
| Bounded pre-acquisition waits | The caller supplies an absolute time through which it may wait. If the slot or image is unavailable, return an explicit deferred result, leaving the latest scene under caller control. Never abandon an acquired image or overwrite an in-flight slot. |
| Rational absolute cadence | Scheduling uses a monotonic epoch and integer tick arithmetic (including 239.76 Hz), avoids accumulating rounded frame periods, and counts skipped ticks rather than shifting the phase. |
| Explicit lifecycle boundaries | Atlas upload, pipeline creation, memory allocation, command recording, device-idle and swapchain rebuild are outside normal draw. A zero extent suspends; errors and surface loss are reported. |
| Separate instrumentation | Fence, upload, acquire, queue submit and present CPU time are visible; optional GPU timestamp spans are read after a fence without waiting for query data. No readback in ordinary draw. |

The public API accepts caller-owned native surface handles (Win32,
Xlib or Wayland) and a fixed-capacity scene. The caller owns these handles
until `Renderer` drops. Resize is an explicit potentially blocking
lifecycle operation. If the surface is lost or a fatal submission error
occurs, recreate the renderer, never continue reusing its synchronization.

The timestamp span measures GPU command execution including possible
acquire-semaphore waits, not display latency. The wait deadline bounds
Vulkan fence/acquire timeouts only; **submission, present, OS scheduling,
drivers, GPU residency, compositors, and display scanout cannot be
hard-deadline guaranteed** on general-purpose hardware. A successful
present may still be replaced in MAILBOX or wait for the display in FIFO.
The experiment does not promise zero stutter.

## Presentation path (second pass)

The default config now prefers the optional
[VK_EXT_present_timing](https://docs.vulkan.org/refpages/latest/refpages/source/VK_EXT_present_timing.html)
revision 3 path, with VK_KHR_present_id2 and the necessary capability
dependencies. The device and **surface** must both advertise support
before the swapchain creation flags are enabled. Ordinary Vulkan 1.0
presentation remains the fallback on older or unsupported drivers.
The SDK 1.4.309 validation layer predates these declarations; a validation
run with such an older layer uses the legacy path while keeping validation
enabled. This is not validation-layer coverage of the modern path.

In the new preferred fast path, no per-present timing structures, result
queue allocations, or timing queries are needed. Enabling the swapchain
flags alone substantially reduced the presentation-call cost on the tested
NVIDIA driver. This changes no shader, texture, blend, render mode or scene
format. It is still an experimental driver-dependent optimization, not a
promise of universal performance.

Timing collection is deliberately separate:

- `--display-timing` uses the driver's asynchronous timing records,
  monotonically increasing present IDs, and a fixed 128-record queue;
  overloaded feedback suppresses **measurement**, never a render request.
  A bounded 32-record poll returns whatever is ready. Older drivers with
  VK_GOOGLE_display_timing can report legacy actual-present timestamps.
- Time domains and swapchain generation are explicit on each record.
  The NVIDIA driver returned stage-local time, so different presentation
  stages must not be subtracted from each other or directly from Rust
  Instant/audio time. A zero timestamp is unavailable, not proof of a
  dropped frame. First-pixel-out is a driver-reported display-engine stage,
  not physical first-pixel-visible or a photodiode measurement.
- `--display-duration-us` tests relative FIFO scheduling. It is not the
  default: some trials incurred another refresh period in presentation.
  Unsupported relative scheduling returns an explicit unavailable error.
- `--trace` writes one row per measured host attempt plus a separate
  file with present IDs and available display timestamps. Join by present
  ID rather than treating the two timestamp epochs as interchangeable.
  Host outcomes: 1 accepted, 2 slot deferred, 3 acquisition deferred,
  4 suspended, 5 rebuild.

See the [presentation-path performance report](../../docs/performance/2026-12-09-vulkan-deadline-preview-presentation.md)
for the repeated A/B results, visible display-engine measurements and
limitations.
## Host/audio clock and scanout-aware experiment (third pass)

The preview now exposes a native clock using the **same nanosecond epoch**
as DeadSync's audio/input host timestamps: QPC on Windows and
CLOCK_MONOTONIC on 64-bit Linux. It brackets native reads to correlate
Rust Instant scheduling rather than assuming the two clock origins match.

On modern surfaces with a calibratable local presentation clock,
[VK_KHR_calibrated_timestamps](https://docs.vulkan.org/refpages/latest/refpages/source/vkGetCalibratedTimestampsKHR.html)
returns paired samples of that stage and the native host. Queue end and
first-pixel-out/visible are calibrated **separately**. Each estimate carries
the driver's reported maximum deviation, native tick resolution, and an
assumed conservative drift allowance (1,000 ppm, refreshed periodically;
not a universal physical bound). The swapchain generation, domain ID, and
stage must match. Unavailable, stale, inconsistent, high-uncertainty or
VRR samples never produce a guessed display time.

Try the phase-aware experiment (explicit topmost is a Win32 diagnostic
option; it does not request keyboard focus):

```powershell
cargo run --release -p deadlib-render-backend-vulkan-preview --example rhythm_preview -- --scanout-aware --topmost --fps 240 --frames 14400 --trace target/scanout.csv
```

The scheduler observes fixed-refresh pixel timestamps, limits phase
correction to 100 us per frame by default, and aims to start rendering
2 ms ahead of the intended refresh. It then learns the presentation
pipeline's additional **whole-refresh delay** from matched present IDs:
a fixed 32-observation history, at least eight observations, at least
80% agreement and three recent agreeing observations. It does not guess
a queue depth or train on missing timestamps. The learned delay is
invalidated on a clock/surface/refresh discontinuity and ages out when
feedback stops. The 256-entry pending prediction ring, calibration state
and traces are bounded and preallocated. The preferred uninstrumented
modern renderer still does no calibration or timing queries.

The public `host_clock::AudioClockSample` accepts the real caller's fresh
music mapping: `valid_at_host_ns`, `music_ns`, and
`music_seconds_per_second` (corresponding to the fields of
`MusicStreamClockSnapshot`). Its `project` method bounds extrapolation
and scales mapping uncertainty by playback rate. Schedule rendering using
the predicted host timestamp, then sample time-dependent scene animation
at that music time. **Never advance playback, modify judgment times, or
predict unobserved input.** The standalone preview uses a synthetic audio
mapping, not live gameplay audio. It falls back to the current timeline
if it lacks a reliable prediction. Trace columns include the earliest
refresh estimate, lag-corrected prediction, uncertainty and the separately
calibrated observed display and queue stages, joined by present ID.

The predicted stage is the driver's first-pixel-out/visible stage,
not a physical measured photon. Confidence is empirical; a presentation
queue can still change suddenly. Scanout-aware mode remains opt-in until
it is validated against wider drivers/refresh rates and actual game traces.

See [the calibrated timing results](../../docs/performance/2026-12-09-vulkan-deadline-preview-clock.md).
## Next phases before the standalone renderer can replace the shared scene path

1. Keep chart and judgments tied to the calibrated audio clock; sample
   input as late as practical and project the scene to the predicted
   display time. Rendering must never adjust the music clock.
2. Validate the calibrated stage clock and learned presentation latency
   against actual external scanout measurements; tune render lead based on
   measured workload tails, and use fresh live audio snapshots.
3. Run visible and long-session traces with audio/input active, multiple
   refresh rates and VRR, old discrete/integrated GPUs, compositor paths,
   full-screen/windowed and power/thermal pressure. Profile driver stalls
   before selecting a different presentation architecture.
4. Expand the fixed-capacity ordered commands to multiple textures,
   rotation, masks, blend modes, meshes, offscreen/ActorFrameTexture passes,
   video uploads and all other application features. Prewarm pipelines,
   bound asset uploads and retire resources without gameplay-time idle
   waits. Compare every supported draw contract and a complete chart trace.

Until those steps pass both correctness and tail-latency gates the independent
raw-Vulkan scene renderer remains standalone. The selectable DeadSync preview
uses the shared native scene renderer and the measured modern WSI policy, as
described in [the integration report](../../docs/performance/2026-12-09-vulkan-preview-integration.md).

## Developer verification

```powershell
cargo test --release --offline --locked -p deadlib-render-backend-vulkan-preview
cargo clippy --offline --locked -p deadlib-render-backend-vulkan-preview --all-targets -- -D warnings
cargo tree --offline --locked -p deadlib-render-backend-vulkan-preview -e all
$env:VK_LAYER_ENABLES = 'VK_VALIDATION_FEATURE_ENABLE_SYNCHRONIZATION_VALIDATION_EXT'
cargo run --release --offline -p deadlib-render-backend-vulkan-preview --example rhythm_preview -- --validation --capture --gpu-timing --frames 240
```

To reproduce the checked-in ABI and shader binaries, use an installed Vulkan
SDK (shaders compiled using SDK 1.4.309.0; ABI generated from pinned
Khronos Vulkan-Headers v1.4.341):

```powershell
python tools/generate_vk.py "$headers/registry/vk.xml"
python tools/verify_abi.py "$headers/include"
glslc --target-env=vulkan1.0 -O shaders/sprite.vert -o shaders/sprite.vert.spv
glslc --target-env=vulkan1.0 -O shaders/sprite.frag -o shaders/sprite.frag.spv
spirv-val --target-env vulkan1.0 shaders/sprite.vert.spv
spirv-val --target-env vulkan1.0 shaders/sprite.frag.spv
```

Run these generator commands from the crate directory; set `$headers` to
a checkout/extracted archive of [Vulkan-Headers v1.4.341](https://github.com/KhronosGroup/Vulkan-Headers/tree/v1.4.341).
ABI verification
requires a matching C compiler (Visual Studio developer prompt on Windows,
cc on Linux) and Rust compiler. The optional Windows A/B tool is built in a
scratch workspace under `target/vulkan-preview-ab`; its dependencies on
the existing renderer and window layer are **not dependencies of this crate**.

```powershell
# From repository root:
python crates/deadlib-render-backend-vulkan-preview/tools/compare_native.py
target/release/vulkan-preview-ab.exe native 3000 240 2 1000
target/release/vulkan-preview-ab.exe preview 3000 240 1 1000
# Fixed scene readbacks (byte-exact comparison on the tested GTX 1650 SUPER):
target/release/vulkan-preview-ab.exe native 1 240 2 1000 target/native.rgba
target/release/vulkan-preview-ab.exe preview 1 240 2 1000 target/preview.rgba
Get-FileHash target/native.rgba,target/preview.rgba
# Verify the preview clock matches DeadSync's native audio clock:
target/release/vulkan-preview-ab.exe clock-check
```

The A/B arguments are backend, measured attempts, Hz (0 uncapped),
preview frame slots, sprite count and optional capture file. Set
`DEADLIB_PREVIEW_IMAGES` to force a particular requested WSI image count;
the surface limits and actual WSI image count still apply.
See [the measured performance report](../../docs/performance/2026-12-09-vulkan-deadline-preview.md).
