# Pass 4: actor-frame texture graphs, streamed uploads and retirement

Reference: Vulkan-through-wgpu 31.0.1. The original application draw
function is unchanged. The independently owned native Vulkan path is
still test-only on Windows x64. No new runtime or development dependency
was added.

## Ordered offscreen rendering

The WGPU reference ensures its active actor-frame textures by graph
position, resolves and uploads all target draw streams, records them
in graph order in one command buffer, and submits that buffer **before
surface acquisition**. The native renderer now uses the same order.
It is not folded into the main surface submit or changed into one submit
per target.

- RGBA8 UNORM and RGBA16 FLOAT attachment families; optional D16 UNORM
  depth, all five blend modes and six depth modes, RGB-only and RGBA
  writes. All eight format/depth/alpha pipeline sets are built at scene
  initialization, not during a warmed draw. Load and clear render passes
  are compatible with the same pipelines and framebuffers.
- Clear the entire allocated target (including padding) and apply the
  clamped logical viewport/scissor for its draws. A first-use target
  clears even when preserve is requested; a retained target preserves
  both color and depth when requested. Depth stores between offscreen
  passes, unlike the discarded main-surface depth.
- Color is transitioned to shader-read layout after its pass. Later
  targets and the main surface can sample it with the authored nearest
  or linear override. Retained inactive graph slots remain sampleable.
  A new target that an earlier pass reads is zero-initialized first;
  ordinary attachment-first targets avoid the redundant zero clear.
- Offscreen command pools and mapped vertex storage rotate independently
  of surface acquire slots. Each offscreen slot is protected by its own
  last queue submission value, including the packed vertex and geometry
  ranges. The existing core geometry resolver and retained cache are
  shared with the main pass. There is no per-target submit, per-frame
  staging allocation or routine device-idle wait.

## Streamed texture updates

Native RGBA and YUV420 updates validate the format, extent, plane
lengths and packed staging size before acquisition. Partial updates
write the top-left subrectangle and preserve the remaining texels.
Each draw slot retains a grow-only mapped staging buffer. The luma,
chroma and RGBA copy ranges are tightly packed and aligned to four
bytes, requiring no padded CPU image or per-upload allocation.

The copy commands and explicit shader-read/transfer barriers go into
the **first** draw submission: the offscreen batch if one exists, the
main surface submission otherwise. No additional submission is used
for video updates. YUV conversion parameters are copied to their
existing uniform buffer only when their values change, using a GPU
copy rather than rewriting a mapped uniform that may still be read
by an earlier frame. Repeated updates to the same texture preserve
their supplied order.

This is the fixture-scoped same-allocation update API. Production
asset replacement, pending texture writes across suspended/failed
surface acquisition, and arbitrary texture lifetime management are
not yet implemented.

## Resource retirement

Graph slots are retained when inactive and replaced only when their
handle, extent, color format or depth allocation changes. Replacement
does not destroy the old image, views, framebuffer, descriptor pool
or depth attachment until the last queue value that could reference
them has completed. The shared sampler/layout owners outlive both
active and retired targets. A monotonic FIFO retirement queue reclaims
only completed entries, while no-device-idle steady frames reuse
their existing allocation.

The live retirement gate test deliberately submits an old target's
commands behind an unsignaled timeline semaphore, replaces its slot,
and proves the old allocation remains pending until the GPU reaches
the completion value. The gate is test-only, uses a separate timeline,
and is released by the host before teardown. The regular ordered
queue remains unchanged.

## Reproduction

Build both release test executables first; use Cargo's printed paths:

```powershell
cargo test --locked --release -p deadlib-render-backend-wgpu --lib --no-run
cargo test --locked --release -p deadlib-render-backend-vulkan --lib --no-run
python tools/wgpu-vulkan-reference/compare-scene.py <wgpu-test.exe> <native-test.exe> --mode aft
python tools/wgpu-vulkan-reference/compare-scene.py <wgpu-test.exe> <native-test.exe> --mode video
```

The AFT mode is the original reference mixed workload (32 ordered
draws inside an offscreen target, followed by the main surface sprite).
The video workload additionally alternates full 640x360 YUV420 uploads
and RGBA updates and changes YUV conversion parameters every frame.
Upload plus draw and present are inside the timing boundary.
The script alternates prebuilt binaries on the same visible 960x540
window, records 48 warmup frames and 1,024 / 1,024 / 2,048 sampled
frames in each of four presentation modes, and compares successful
presents, reported vertex counts and pixel digests.

Differential matrices read actual RGBA bytes, not just hashes, at
96x96. The AFT matrix covers 540 cases: all 60 previous scene fixtures
inside each format/depth/alpha family, padded viewport, preservation,
retained depth, resize and inactive slots, and a three-target chain
with independent transient geometry streams and a forward reference.
The video matrix covers 24 captures, full and partial updates,
non-four-byte chroma rows, repeated updates before one submit,
conversion changes, no-write reuse, and both main/AFT destinations.

Validation stress, separately from performance:

```powershell
$env:DEADLIB_WGPU_PACING_VISIBLE = '1'
$env:DEADLIB_WGPU_PACING_FRAMES = '256'
# Run both tests again with DEADLIB_NATIVE_WSI_FORCE_FENCES=1.
cargo test --locked --release -p deadlib-render-backend-vulkan --lib native_aft_validation_stress -- --ignored --nocapture --test-threads=1
cargo test --locked --release -p deadlib-render-backend-vulkan --lib native_video_validation_stress -- --ignored --nocapture --test-threads=1
cargo test --locked --release -p deadlib-render-backend-vulkan --lib native_aft_retirement_stress -- --ignored --nocapture --test-threads=1
Remove-Item Env:DEADLIB_NATIVE_WSI_FORCE_FENCES -ErrorAction SilentlyContinue
cargo test --locked --release -p deadlib-render-backend-vulkan --lib target_retirement_waits_for_actual_gpu_completion -- --ignored --nocapture --test-threads=1
```

The 512-frame replacement stress alternates three-target graphs,
resizing and switching color/depth allocation, with inactive slots
sampled between replacements. Unit tests verify FIFO retirement
ordering with multiple resources sharing one value. The GPU gate
requires timeline support; regular AFT/video and replacement stress
also exercise the forced fence-pool implementation.

## Measured result

Windows x64, Rust 1.100.0, NVIDIA GeForce GTX 1650 SUPER (driver
610.88). Both backends used the native Vulkan surface with actual
two-image swapchains and graphics/present queue family 0. All
samples presented successfully: 16,384 frames per backend for AFT
and another 16,384 per backend for video, excluding warmup and
readbacks. All 540 AFT and 24 video captures matched **byte for byte**;
the preceding 60 main-pass comparisons also remain available.

Milliseconds between frame starts; medians of the three run
percentiles, and largest observed interval across the three runs:

### Original mixed AFT workload

| Mode | WGPU p50 | Native p50 | WGPU p95 | Native p95 | WGPU p99 | Native p99 | WGPU max | Native max |
|---|---:|---:|---:|---:|---:|---:|---:|---:|
| Mailbox | 0.699 | 0.440 | 0.857 | 0.574 | 0.968 | 0.665 | 4.524 | 1.507 |
| Mailbox + pressure | 0.705 | 0.458 | 0.877 | 0.608 | 0.992 | 0.695 | 1.996 | 2.095 |
| Immediate | 0.695 | 0.439 | 0.867 | 0.568 | 0.985 | 0.676 | 2.100 | 0.914 |
| FIFO | 4.167 | 4.167 | 4.319 | 4.328 | 4.387 | 4.450 | 4.592 | 5.309 |

Each captured frame matched `6a2bf4874cc45977`, the original mixed
reference digest from pass 1.

### Mixed AFT + 640x360 streamed YUV420/RGBA updates

| Mode | WGPU p50 | Native p50 | WGPU p95 | Native p95 | WGPU p99 | Native p99 | WGPU max | Native max |
|---|---:|---:|---:|---:|---:|---:|---:|---:|
| Mailbox | 0.796 | 0.486 | 0.962 | 0.623 | 1.056 | 0.746 | 1.859 | 1.725 |
| Mailbox + pressure | 0.796 | 0.497 | 0.956 | 0.629 | 1.107 | 0.741 | 2.322 | 2.024 |
| Immediate | 0.765 | 0.484 | 0.942 | 0.645 | 1.066 | 0.741 | 2.118 | 4.703 |
| FIFO | 4.166 | 4.166 | 4.321 | 4.311 | 4.385 | 4.415 | 5.822 | 5.577 |

Each captured frame matched `bbd57049db5f743e`. All uncapped
medians improve substantially (35–39%) and uncapped p99 improves
in every case. FIFO is refresh-limited, with identical median
cadence and small p99 regressions. The native video immediate mode
had one 4.703 ms maximum, worse than the reference. These are not
complete stutter-parity or physical display timing measurements.
Do not promote the prototype on these results alone.

Both AFT and video validation stress tests account for every
attempted frame (1,216 plus four capture frames per test/mode), with
split surface and non-surface submits, zero-size suspension, real
extent changes and warmed allocation checks. The retirement test
uses actual completion gating and the 512-frame replacement stress
exercises both completion implementations.

## Remaining integration gates

This section describes the end of pass 4. See
[pass 5](native-application.md) for the subsequent application facade.

The live prototype owns its native resources, but is still not a
production backend. Complete production texture creation/update/
replacement/deletion integration and pending uploads on acquisition
failure, configurable camera fallback, adapter/device/platform
negotiation, surface-loss recovery, the application's screenshot and
present-completion telemetry, and real gameplay/long-session and
additional-hardware pacing tests remain necessary. The WGPU renderer
must remain selectable until those are proven, especially frame-time
tails and actual gameplay stutter reports.
