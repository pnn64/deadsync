# Pass 5: application-facing Vulkan WGPU-style preview

The native path is no longer confined to fixtures. It implements the
real application's renderer facade, while the default and both existing
Vulkan renderer choices remain unchanged. The reference is still the
original Vulkan-through-wgpu 31.0.1 implementation.

This records the original Windows preview milestone; [pass 9](native-linux.md)
subsequently extends the same opt-in route to Linux X11 and Wayland.

## Explicit preview

On Windows x64 (not Win7), both a compile-time feature **and** an
environment opt-in are required. With the existing **Vulkan (wgpu)**
renderer selected:

```powershell
$env:DEADSYNC_NATIVE_VULKAN_PREVIEW = '1'
cargo run --release --features native-wgpu-vulkan-preview --bin deadsync
Remove-Item Env:DEADSYNC_NATIVE_VULKAN_PREVIEW
```

Without the feature, the code is not built into the application. With
the feature but without the environment variable, the existing WGPU
backend is still selected. The old native Vulkan renderer is unaffected.
No new dependency package was added. This remains a preview, not a
default change or a declaration of universal frame-time parity.

## Application texture ownership and pending uploads

`assets.rs` owns Vulkan images, conversion buffers and descriptor
allocations on the render thread. The facade's texture object is an
opaque session token containing an immutable copy of the prebuilt
descriptor bindings. The application still owns its normal dense
texture handle map. The hot draw path resolves an application texture
once from that map and checks its device/session identity, without a
second registry hash or an Arc clone for each draw.

Creation and updates copy source bytes directly into reusable mapped
upload pages while the caller's image is valid. A pending transfer
command buffer accumulates all writes in order. The renderer prepends
that command buffer to the next existing offscreen or main submission;
it does not add a submit or wait per texture. Both the transfer command
and its pages remain owned by the batch until its queue value completes.
RGBA and YUV partial writes and conversion parameter updates use the
same native transfer/barrier semantics as pass 4.

Pending uploads survive a zero-sized drawable, skipped surface
acquisition, mode change and surface recreation. Explicit idle/cleanup
can flush them without a surface. On discrete GPUs, upload pages
prefer host-visible system memory to avoid exhausting a small
host-visible VRAM aperture. Ordinary batches reuse their pages without
allocation; completed large multi-page loading bursts discard excess
pages, retaining up to 32 MiB or the two largest pages, whichever is
larger.

Dropping a token (including on another thread) publishes its identity
to a shared drop queue. The render thread drains it without taking a
lock on normal no-drop frames. Retired resources remain alive through
the last submission that could reference them. If a pending upload
exists, they are held until that pending batch is actually submitted
and completed. This covers replacement before the first draw, normal
in-flight replacement, and direct token drop. Old tokens cannot be
used in another preview device/session. Target retirement from pass 4
continues to work independently.

## Completion reporting and recovery

`completion.rs` keeps the reference's separate nonzero wrapping
present IDs (not queue submission indices). After queue maintenance,
it publishes completed present IDs with the Windows QPC host clock,
the same smoothed interval and once-per-observation reporting
semantics. The native queue is render-thread-owned, so the atomic
callback cell and callback allocation are unnecessary. Native
`DrawStats` includes all the backend prepare/upload/setup/record,
submit/acquire/present/wait and retained-storage fields. Presentation
telemetry still denotes GPU work completion, not physical scanout.

The facade now supports screenshot requests/capture, caller-provided
fallback cameras, surface resize, mode changes, idle and cleanup.
Reconfiguration retains texture tokens, AFT graphs, pending transfers,
cached geometry and mapped allocation capacity. A changed surface
format rebuilds only the main compatible pipeline set. An actual lost
native surface can be destroyed and recreated on the existing instance
and device, checking queue presentation support again. A transient
zero native extent suspends drawing; a fixed native extent reported
by Vulkan takes priority over a stale resize notification. Pending
uploads are not discarded in either case. The initial implementation
hit a transient extent mismatch during a visible timing run; the
recovery logic was updated rather than hiding the error in timing
statistics.

## Differential tests

Both reference and native paths execute the same existing public
`deadlib_render::Backend` calls. Build one optimized test binary:

```powershell
cargo test --locked --release -p deadlib-render --features native-wgpu-vulkan-preview --test native_wgpu_preview --no-run
python tools/wgpu-vulkan-reference/compare-app.py <printed-test.exe>
```

The script selects the reference and preview in separate processes
using the environment flag, verifies that each path actually selected
the intended backend, rejects Vulkan validation errors, and compares
indexed raw screenshot bytes. It checks all 60 main, 540 AFT and 24
streamed fixture captures, with a nonidentity caller projection,
plus suspended writes/replacement, screenshot request retention,
fallback projection change, actual 101x79 resize, mode change and
128 in-flight asset replacements. It then alternates the exact same
release executable in reference and native modes for the real
application-facade timing workload, with and without 640x360 video
updates, no concurrent compilation, and no skipped attempts hidden.

The backend's independent lifecycle test additionally asserts the
actual live/retired counts, deferred uploads before submission,
cross-thread token drop, real Win32 surface recreation with pending
writes, completion IDs, 64 replacement frames and no warmed Rust
allocations across update and draw. Run it in both completion modes:

```powershell
cargo test --locked --release -p deadlib-render-backend-vulkan --lib native_application_texture_lifecycle -- --ignored --nocapture --test-threads=1
$env:DEADLIB_NATIVE_WSI_FORCE_FENCES = '1'
cargo test --locked --release -p deadlib-render-backend-vulkan --lib native_application_texture_lifecycle -- --ignored --nocapture --test-threads=1
Remove-Item Env:DEADLIB_NATIVE_WSI_FORCE_FENCES
```

## Measured result

Windows x64, Rust 1.100.0, NVIDIA GeForce GTX 1650 SUPER (driver
610.88); both backends used native two-image swapchains and graphics
queue family 0. The final release executable was alternated between
the real facade's reference and preview modes. All 627 indexed
captures matched byte for byte, including the odd-sized surface
capture and pending-write/replacement sequence. Both 16,384-frame
workloads accounted for every attempted timed frame.

Milliseconds between frame starts; medians of the run percentiles,
largest observed interval across three runs (1,024 / 1,024 /
2,048 samples per mode):

### Mixed AFT, real application facade

| Mode | WGPU p50 | Native p50 | WGPU p95 | Native p95 | WGPU p99 | Native p99 | WGPU max | Native max |
|---|---:|---:|---:|---:|---:|---:|---:|---:|
| Mailbox | 0.701 | 0.439 | 0.862 | 0.582 | 0.969 | 0.705 | 2.138 | 1.607 |
| Mailbox + pressure | 0.706 | 0.450 | 0.850 | 0.579 | 0.930 | 0.683 | 2.128 | 1.733 |
| Immediate | 0.683 | 0.431 | 0.831 | 0.559 | 0.947 | 0.653 | 2.255 | 1.576 |
| FIFO | 4.167 | 4.167 | 4.305 | 4.313 | 4.386 | 4.418 | 4.935 | 5.113 |

Capture digest `6a2bf4874cc45977` in every mode/run.

### Mixed AFT + 640x360 streamed YUV420/RGBA, real application facade

| Mode | WGPU p50 | Native p50 | WGPU p95 | Native p95 | WGPU p99 | Native p99 | WGPU max | Native max |
|---|---:|---:|---:|---:|---:|---:|---:|---:|
| Mailbox | 0.789 | 0.477 | 0.956 | 0.622 | 1.120 | 0.805 | 2.038 | 1.870 |
| Mailbox + pressure | 0.790 | 0.494 | 0.970 | 0.629 | 1.131 | 0.742 | 2.199 | 1.653 |
| Immediate | 0.773 | 0.479 | 0.946 | 0.620 | 1.113 | 0.733 | 2.249 | 1.848 |
| FIFO | 4.170 | 4.166 | 4.309 | 4.333 | 4.390 | 4.411 | 4.748 | 5.327 |

Capture digest `bbd57049db5f743e` in every mode/run. This includes
actual public `update_texture` and `update_yuv420_texture` calls
before every draw, not just the earlier borrowed-data prototype.

Uncapped medians are 36–40% lower and uncapped p99 and largest
observed intervals improve in both workloads. FIFO median cadence
is refresh-limited; FIFO p99 and the largest observed intervals
remain slightly worse. Thus the preview is useful for real game
testing, not a production promotion or proof of stutter parity.

The independent lifecycle and existing AFT/video/clear validation
stress passed both actual timeline and forced fence-pool completion.
The allocation counter reports no warmed Rust allocation across the
application's streamed update and draw. A 40 MiB loading burst of
40 create/drop-before-submit textures was retained through the pending
transfer, then reclaimed all retired resources and trimmed retained
staging to at most 32 MiB in each completion mode. The completion unit tests
cover nonzero ID wrap, separate submission/present IDs, smoothing
and once-only interval reporting; the drawable unit test covers
fixed changed extents, zero/minimized extent and variable extent.

## Still required before changing the default

This section describes the end of pass 5. See
[pass 6](native-allocator.md) for the subsequent allocation work.

The preview retains a simpler allocator (dedicated memory per image
and per asset's descriptor pool), supports the tested Windows x64
native Vulkan device/format configuration, and requires an initial
drawable for scene initialization. Wider device-memory budget and
allocation-count testing, device/adapter negotiation parity and
other platforms, actual song/long-session and additional GPU
tail-latency tests remain necessary. The WGPU backends for DirectX,
Metal and OpenGL also still rely on WGPU. No production backend
selection or dependency removal should be inferred from the preview.
