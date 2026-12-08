# Native Vulkan migration: preserve the wgpu reference

**Final state:** [WGPU was removed from the workspace](removed.md). Prior passes below are historical records; their reference executables must be preserved from the corresponding build, since the old backend no longer builds from this tree.

Reference revision: `f0255b8e4`, with wgpu, wgpu-core and wgpu-hal
**31.0.1** from the workspace lockfile. The existing hand-written
Vulkan backend is **not** the reference for this migration. Do not swap
the two backend selections or change their configuration labels until
the replacement has been validated.

Migration milestones: [native WSI and ordered submission](native-wsi.md),
[native main-pass rendering and resource ownership](native-scene.md), and
[actor-frame graphs, streamed textures and retirement](native-offscreen.md),
[application-facing native preview](native-application.md), and
[GPU memory/descriptor allocation and pressure](native-allocator.md), and
[sustained live gameplay and deadline tails](native-live.md), and
[adapter and device negotiation](native-adapter.md), and
[Linux X11/Wayland support](native-linux.md), and
[explicit WGPU-free build](native-only.md).

## First extraction

The renderer-owned completion cell has been extracted unchanged into
`present_completion.rs`, independent of the GPU API. The main
`draw` function (including acquisition, submit/notification/present
order, optional wait, screenshot exception and telemetry sampling)
is byte-for-byte identical to the reference revision. Resource
ownership remains in wgpu.

A statically dispatched frame-driver extraction was implemented and
measured first. Although it matched pixels and the median FIFO
interval, uncapped run medians and p99 intervals were worse: across
four alternating runs per implementation, immediate p50 was 0.685
ms versus 0.779 ms, p99 0.933 ms versus 1.219 ms. One FIFO run also
had an 8.42 ms maximum. That candidate was **discarded**, rather
than accepting a possible pacing regression just to add a wrapper.

The surface policy is also separate from API types. Reconfiguration
still preserves the same format, usage, alpha and present choices,
including fallback order and requested maximum latency of zero.
Initialized buffers no longer call wgpu's `DeviceExt` convenience
wrapper: the renderer explicitly performs padded allocation,
mapped-at-creation copy and unmap. This is intentionally the same
staging behavior, not a change to host-memory allocation.

No new runtime dependency or rendering mode is introduced. This
pass does **not** remove the wgpu package or its core/HAL dependencies
yet. The native Vulkan queries in the tests use the already resolved
`ash` package as a read-only reference probe. Never acquire, submit,
present or destroy native handles while wgpu owns their state.

On the reference Windows build, `cargo tree -p wgpu --edges normal`
contains 77 distinct package/version entries including wgpu itself.
Many are shared with other workspace consumers; this is not a promise
that removing wgpu alone would drop all 77 entries from Cargo.lock.
The largest remaining layers are the core resource/queue tracker,
HAL driver implementations, Naga translation and GPU allocation.

## Details to retain in the native implementation

These are the reference implementation's actual contracts, not
assumptions based on the old native renderer.

| Boundary | Reference behavior |
|---|---|
| Surface configuration | Requested frame latency = 0. Core clamps to the HAL range. Native Vulkan HAL maps the range from `minImageCount - 1` to `maxImageCount - 1` (max zero means unlimited), then requests effective latency + 1 images. The driver can provide more. |
| Acquisition | Core uses a 1-second timeout. Before recycling the next rotating acquire semaphore, HAL waits for the prior submission value which used it. Advance the slot only after successful acquisition. |
| Windows FIFO / FIFO relaxed | Native WSI passes an acquisition fence as well as the acquire semaphore, waits for that fence after acquiring, and resets it. This matters for CPU pacing. |
| Presentation | Acquire semaphore is waited on once, by the first submission using the image. Presentation semaphore storage is associated with the actual swapchain image, not an assumed three-frame ring. Presentation resets the CPU-side usage state even on errors. |
| Main frame | Uploads and ordered AFT passes before acquiring; record main pass; finish/submit; register completion; present; optionally wait for the submission. Screenshot readback waits separately. |
| Timing | Callback timestamp measures GPU submission retirement, not physical scanout. Current telemetry uses QPC on Windows and an unknown host clock elsewhere. Do not conflate frame-start intervals with displayed frames. |
| Reconfigure | Skip zero-sized drawables; recover lost/outdated surfaces; present suboptimal images before reconfiguration; skip timeout/occluded/validation outcomes. Preserve depth/projection/pipeline rebuilding behavior. |
| Resource lifetime | Wgpu core owns pending buffer writes, staging copies, resource usage transitions, submission completion and deferred resource destruction. Native operations must replace all associated lifetime/synchronization invariants together. |

Relevant source locations in the locked upstream packages: wgpu-core
`src/instance.rs`, `src/present.rs`, `src/device/queue.rs`,
`src/device/surface_config.rs`; wgpu-hal
`src/vulkan/swapchain/native.rs`, `src/vulkan/mod.rs` and
`src/vulkan/device.rs`. The test-side native WSI probe compares actual
Vulkan capability ranges and actual swapchain image count to the
reference policy. It estimates the FIFO fence requirement by the
reference source rule; it does not inspect private semaphore/fence
handles.

## Reproducing acceptance tests

Windows x64, native Vulkan-capable adapter:

```powershell
$env:DEADLIB_WGPU_PACING_VISIBLE = '1'
$env:DEADLIB_WGPU_PACING_FRAMES = '512'
cargo test --locked --release -p deadlib-render-backend-wgpu --lib vulkan_presentation_reference -- --ignored --nocapture --test-threads=1
cargo test --locked --release -p deadlib-render-backend-wgpu --lib pipeline_switches_preserve_camera_pixels -- --ignored --nocapture --test-threads=1
```

The pacing test creates a temporary 960x540 surface and runs the actual
render path with mixed sprite, YUV, mesh and cached textured mesh draws,
including an ordered offscreen pass. It warms 48 frames per case, then
records frame-start intervals, draw duration and the acquire/submit/
present/wait components at p50/p95/p99/max, present outcomes, vertex
counts and a readback pixel checksum outside each timed sample.
Mailbox with and without back pressure, immediate and FIFO are separate
cases. Without the environment variable the window is hidden; use the
visible mode for meaningful native present pacing.

For the original reference, make a detached worktree at `f0255b8e4`
with LF checkout (`git -c core.autocrlf=false worktree add --detach
<baseline> f0255b8e4`) and apply `pacing-baseline.patch` in that
worktree. It adds only the pacing test, not changes to the renderer.
Build both release test binaries before timing; alternate them on the
same GPU without concurrent compilation or other benchmarks.

This is a focused real-surface timing regression, not a whole-song
stress test or a measurement of physical scanout. In later passes,
retain these tests and add long-session captures of heavier gameplay,
video updates, resizing, minimize/restore and recovery. Prioritize
p99/p99.9 frame times and missed deadlines above average FPS.

## Measured results

Windows x64, Rust 1.100.0, NVIDIA GeForce GTX 1650 SUPER (driver
610.88), visible 960x540 native Vulkan surface, optimized release
builds. The final extraction and reference were alternated in three
runs each (1,024, 1,024 and 2,048 frames per case, excluding warmup).
Values below are milliseconds between frame starts: medians of the
per-run percentiles, with the worst observed interval across the runs
in the last two columns.

| Mode | Original p50 | Extracted p50 | Original p95 | Extracted p95 | Original p99 | Extracted p99 | Original max | Extracted max |
|---|---:|---:|---:|---:|---:|---:|---:|---:|
| Mailbox | 0.722 | 0.704 | 1.010 | 0.919 | 1.319 | 1.219 | 2.957 | 4.002 |
| Mailbox + back pressure | 0.707 | 0.701 | 0.848 | 0.933 | 1.013 | 1.232 | 6.516 | 4.487 |
| Immediate | 0.762 | 0.732 | 0.984 | 0.957 | 1.201 | 1.262 | 2.552 | 5.815 |
| FIFO | 4.167 | 4.166 | 4.329 | 4.334 | 4.410 | 4.460 | 26.686 | 33.779 |

The retained extraction preserves the original draw sequence and
median cadence. Uncapped tail times vary across runs, including
reference-only runs; both implementations also had occasional large
FIFO outliers. These short tests do **not** establish stutter-free
long-session equivalence or a performance improvement in every
percentile. This is why synchronization and the draw path remain
unchanged in the first pass.

All sampled frames submitted successfully, reporting 132 vertices per
frame; the readback checksum was `6a2bf4874cc45977` in every case.
The read-only native WSI probe observed minImageCount=2,
maxImageCount=8, requested count=2, **actual count=2**, graphics
queue family 0 for mailbox, immediate and FIFO. The existing native
renderer instead uses a fixed three-slot frame ring. These different
policies are an investigation target, not proof of the reported
stutter's cause.

The release backend tests pass, including the 48 pipeline-switch and
10 offscreen-preservation comparisons on both Vulkan and DX12,
initialized-buffer bytes and padding against `DeviceExt`, projection
resize on OpenGL/Vulkan/DX12, texture-upload recovery and backface
culling. OpenGL pixel capture cannot run here because its surface
does not support COPY_SRC; the original reference fails the same
capture precondition.

## Subsequent migration boundary

Pass 2 implements and tests the independent [native Vulkan WSI prototype](native-wsi.md).

Replace the Vulkan implementation in a separately selectable/tested
path, using the now explicit surface and completion policies as the
starting contract. First reproduce WSI
configuration and native synchronization as a unit, then command
recording and barriers, staging/upload and deferred destruction,
and pipeline/shader creation. Keep the proven wgpu path selectable
until the replacement matches pixels, successful submissions and
frame pacing. Only remove core/HAL or compiler dependencies when
the corresponding native path has actually replaced their last
production consumer; keep non-Vulkan WGPU backends working too.
