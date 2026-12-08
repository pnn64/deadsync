# Pass 2: independently owned native Vulkan WSI

The reference remains Vulkan-through-wgpu 31.0.1. Neither of the
selectable renderers has been switched to the prototype. The existing
wgpu draw function remains unchanged.

The next layer now runs on real Vulkan without using wgpu's device,
surface, queue or any of its resource handles. It is compiled only
into the Windows x64 native Vulkan test binary until complete-renderer
parity is established:

- `deadlib-render-core/src/wgpu_surface_policy.rs`: shared surface
  preferences and native image-count/FIFO-fence rules. Both the wgpu
  adapter and the independent native WSI use the same contract.
- `wgpu_wsi/context.rs`: independent instance/surface/device ownership,
  family-zero graphics/present queue, high-performance device selection,
  timeline feature negotiation and optional Khronos validation.
- `wgpu_wsi/swapchain.rs`: real Vulkan format/color-space/usage/alpha
  selection, minimum-latency image count, swapchain recreation and
  acquire/present semaphore ownership.
- `wgpu_wsi/queue.rs`: ordered submission values with core or KHR
  timeline semaphores, a legacy fence-pool fallback, and the same
  alternating binary relay dependency that wgpu-hal uses between
  successive submissions on its single queue.
- `wgpu_wsi/clear.rs`: a small test renderer with independent command
  pools, image views, framebuffers, explicit image transitions and
  verified readback. It is deliberately not the old Vulkan renderer.

No external package was added in this pass; the prototype uses the
existing native Vulkan crate's Ash dependency. Wgpu remains necessary
for the current full renderer and the reference.

## Synchronization contract

Acquire slots and image indices have distinct lifetimes. There is one
rotating acquire semaphore per **actual** swapchain image. Before
reusing its slot, wait for its most recent submission value (one
second timeout). The slot advances only after successful acquisition;
the image index comes from Vulkan. On Windows FIFO/FIFO-relaxed the
dedicated acquire fence is waited and reset before recording.

The first submission using an acquired image consumes its acquire
semaphore. Each subsequent submission uses the ordered relay dependency
and signals another semaphore from that image's retained presentation
pool. Present waits on all of those signals. The CPU frame state is
reset before the present call, and the semaphores are safe for reuse
after reacquiring that same image. The submission completion value of
the final submission also protects the acquire slot's command pool.
Non-surface submissions advance the same queue-wide completion/relay
sequence without touching the acquired image's semaphore pool.

Completion is polled immediately after each successful submission,
before presentation, mirroring wgpu-core's lifetime maintenance. The
explicit back-pressure/readback wait also performs maintenance. This
ordering matters: merely observing completion at the end of the frame
is not equivalent to maintaining the reference queue before present.

No device-idle wait is performed on routine frames. Reconfiguration and
teardown wait for idle, destroy dependent framebuffers/views before
destroying the old swapchain, and pass its handle to
`vkCreateSwapchainKHR`. For the prototype, teardown intentionally favors
unambiguous ownership and partial-failure cleanup; optimize any redundant
resize/teardown waiting separately from steady-state pacing.

The native tracker handles timeout/outdated/lost results distinctly,
reports suboptimal images, and retains the original Intel invalid-index
recovery rule. Actual spontaneous surface-loss recovery, multiple
devices and platforms outside the tested Windows desktop path still
need integration/validation.

## Live checks

Use a matching clear-only reference, not the mixed game rendering
fixture from pass 1. On Windows x64 with a Vulkan GPU:

```powershell
$env:DEADLIB_WGPU_PACING_VISIBLE = '1'
$env:DEADLIB_WGPU_PACING_FRAMES = '1024'
$env:DEADLIB_WGPU_PACING_CLEAR_ONLY = '1'
cargo test --locked --release -p deadlib-render-backend-wgpu --lib vulkan_presentation_reference -- --ignored --nocapture --test-threads=1
cargo test --locked --release -p deadlib-render-backend-vulkan --lib native_wsi_pacing -- --ignored --nocapture --test-threads=1
```

Build both binaries before final timing and alternate them without
competing compiles. The clear color, visible 960x540 surface, warmup,
four presentation/back-pressure cases and output digest match. The
native prototype only clears color; the WGPU reference still runs
the normal draw path including its depth target, validation/tracker
and completion callback. The timing is therefore a WSI/clear
milestone, not a comparison of the complete gameplay renderers.

Validation stress (not a performance comparison):

```powershell
$env:DEADLIB_WGPU_PACING_FRAMES = '256'
cargo test --locked --release -p deadlib-render-backend-vulkan --lib native_wsi_validation_stress -- --ignored --nocapture --test-threads=1
$env:DEADLIB_NATIVE_WSI_FORCE_FENCES = '1'
cargo test --locked --release -p deadlib-render-backend-vulkan --lib native_wsi_validation_stress -- --ignored --nocapture --test-threads=1
Remove-Item Env:DEADLIB_NATIVE_WSI_FORCE_FENCES
```

The stress mode requests Khronos synchronization validation, uses two
surface submissions per frame plus repeated non-surface submissions,
tests back pressure, suspends zero-sized draws and reconfigures the
real window between 960x540 and 641x359. It verifies uniform readback,
monotonic completion, warmed Rust allocation behavior and counts
validation errors including destruction.

## Measured result

Windows x64, Rust 1.100.0, NVIDIA GeForce GTX 1650 SUPER (driver
610.88). Both independent devices selected graphics/present queue
family 0. Native and wgpu selected BGRA8 UNORM, requested two
swapchain images, and actually received two images (min=2, max=8).
Only FIFO used the dedicated acquisition fence.

The final queue implementation polls completion after each submission
before present. An earlier version polled at the end of the frame; it
was replaced to match the reference core's actual maintenance order,
not to introduce a frame delay.

Three alternating release runs per implementation (1,024, 1,024,
2,048 measured frames per case, after 48 warmup frames). All native
attempts were accounted for; no skipped frames or reconfiguration
restarts occurred in the pacing runs. Values are milliseconds between
frame starts, medians of the run percentiles and the largest observed
interval in the last two columns.

| Mode | WGPU p50 | Native p50 | WGPU p95 | Native p95 | WGPU p99 | Native p99 | WGPU max | Native max |
|---|---:|---:|---:|---:|---:|---:|---:|---:|
| Mailbox | 0.531 | 0.347 | 0.748 | 0.500 | 0.865 | 0.936 | 2.413 | 2.729 |
| Mailbox + pressure | 0.493 | 0.359 | 0.651 | 0.513 | 0.780 | 0.689 | 2.235 | 2.480 |
| Immediate | 0.492 | 0.408 | 0.670 | 0.669 | 0.865 | 0.829 | 2.745 | 2.439 |
| FIFO | 4.162 | 4.183 | 4.362 | 4.411 | 4.466 | 4.599 | 5.071 | 5.837 |

All 16,384 measured frames per implementation presented; all 960x540
readbacks produced the identical pixel checksum
`6af18931349d5d25` (RGBA `[32, 96, 159, 255]`). The native clear
has lower unconstrained median CPU/frame intervals, but mailbox and
FIFO p99 are not yet better. In particular native FIFO spends more
time in present and less in acquire than the WGPU draw path. Do **not**
infer full-renderer pacing parity or promote the prototype from
these results. The remaining render command/depth/resource workload
must be matched before diagnosing or accepting this difference.

Both the genuine timeline and the forced legacy fence-pool stress
paths passed synchronization validation with zero errors. Each used
1,216 attempted frames (1,024 sampled plus warmup) and four capture
frames, split surface submissions, non-surface submits, real extent
changes, and zero-size suspension. Odd-sized 641x359 readbacks produced
`b7db40cbb9866d8f`; the original size returned to the reference digest.
The warmed allocation check also passed. Deterministic unit tests
exercise mismatching acquire slot/image indices and repeated acquired
image submissions, plus native format/color-space/alpha/mode fallbacks.

The next stage is native resource ownership and command recording for
the reference's real draw batches, not replacement of the currently
selectable Vulkan renderer. Continue comparing full pixels, submission
success and frame-time tails against the original backend.
