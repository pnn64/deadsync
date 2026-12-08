# Pass 6: GPU suballocation and descriptor pressure

The opt-in Windows native preview from pass 5 remains the only application
route into this implementation. Normal Vulkan (wgpu) and native Vulkan
selection are unchanged. No new external dependency or crate was added.

The preceding prototype allocated VkDeviceMemory for every image and
buffer and a descriptor pool for every asset. The application facade's
steady-state timings were fast, but a representative asset-loading burst
was significantly slower than WGPU. This pass measures and fixes that
resource-pressure bottleneck rather than accepting fast draw averages
as proof of whole-backend performance.

## Native memory allocator

`wgpu_wsi/memory.rs` owns Vulkan blocks per memory type and resource
class. The physical-device memory properties are cached once.

- Independent buffer and optimal-image blocks avoid sharing
  bufferImageGranularity pages across incompatible classes.
- Each allocation uses the actual Vulkan size and alignment. A sorted
  free-range list splits aligned spans and coalesces both adjacent
  ranges on completion-safe release. Large resources and resources
  requiring or preferring dedicated allocation retain standalone
  memory; Vulkan 1.1 requirements2 supplies the dedicated requirements.
- Host-visible buffer blocks map once. Noncoherent suballocations
  receive atom-aligned, atom-padded ranges, so flushes cannot overlap
  another owner's atom. Dedicated allocations flush their whole range.
- Device-local image memory avoids host-visible VRAM where a suitable
  type exists on discrete GPUs; upload pages prefer host system memory.
  Memory types remain ranked by required and preferred flags. Heap
  exhaustion can release unused blocks, retry a smaller allocation
  and fall back to other compatible memory types. Device loss is not
  treated as recoverable allocation pressure.
- Ordinary blocks start at 32 MiB for images and 8 MiB for buffers,
  capped by the memory heap size. Empty excess blocks are destroyed,
  retaining at most one empty block per class/type. Existing
  completion-protected owners determine when suballocations may be
  returned; no extra queue wait or allocation lock occurs on warmed
  draws.

The native screenshot buffer still has its independent readback
allocation. Its behavior and timing boundary are unchanged.

## Descriptor slabs

`wgpu_wsi/descriptors.rs` allocates 384 compatible texture descriptor
sets per slab. The creation path deduplicates the authored sampling
variants, allocates every variant in one Vulkan call and writes all
sampler/image/uniform bindings with one update. The render thread uses
the same retained raw binding table as before, without per-draw pool
access. Retired sets are reclaimed in batches only when capacity is
needed. Fully retired current slabs reset; other slabs are weakly
indexed and destroyed when their last owning resource has retired.
The asset and AFT lifetime rules remain exactly the preceding pass's
queue-completion rules.

## Measured loading/replacement pressure

Build the application facade test binary in release mode:

```powershell
cargo test --locked --release -p deadlib-render --features native-wgpu-vulkan-preview --test native_wgpu_preview --no-run
python tools/wgpu-vulkan-reference/compare-allocator.py <printed-test.exe>
```

The optional `--dedicated <preserved-before-pooling-test.exe>` adds
the exact earlier native implementation. The fixture creates 1,536
RGBA textures (four sizes, 32x32 through 256x256) and 64 YUV420
textures, draws all 1,600 in one frame, completes GPU upload, replaces
eight groups of 128 textures with a draw between each group, captures
the final frame and disposes all assets. Capture is outside the timing
boundary. Median of three alternating release runs on Windows x64,
Rust 1.100.0, NVIDIA GTX 1650 SUPER driver 610.88 (milliseconds):

| Backend | Create | Load + draw + idle | Replace 1,024 | Dispose |
|---|---:|---:|---:|---:|
| WGPU reference | 106.404 | 132.639 | 96.258 | 9.230 |
| Native dedicated (before) | 546.770 | 592.441 | 653.370 | 635.590 |
| Native pooled | 45.960 | 68.860 | 31.952 | 6.906 |

Every run matched capture digest `e31b4fca59d90e5e`. The pooled
implementation fixes the substantial prior loading regression and
is faster than WGPU at every measured lifecycle stage, including
the upload/draw/idle boundary. This is a representative fixture,
not a claim that all asset sizes or devices improve identically.

The independent live allocation stress creates 4,608 assets (including
odd extents), uploads them, releases alternating slots, replaces
those slots with different sizes and finally drops every texture.
On the tested GPU 4,629 live suballocations occupied just **four**
VkDeviceMemory allocations (56 MiB reserved, ~27 MiB used including
renderer/transfer buffers) and 48 descriptor slabs. Replacement
reused the same four memory blocks, and full release left only
renderer/retained upload storage and one cached descriptor slab.
The test exceeds the common 4,096 Vulkan allocation-count limit
without creating one device allocation per texture. The randomized
free-range unit test checks 20,000 allocations/releases against
a scalar first-fit reference; the split/merge test verifies exact
coalescing. The pressure and application-lifecycle tests pass with
both timeline completion and forced fence completion, with Khronos
synchronization validation enabled and no reported Vulkan errors.
The native unit suite passes all 22 non-ignored tests.

## Existing rendering regression comparison

All 627 application-facade screenshot comparisons still match
byte for byte. The same release app-facade benchmark measured 16,384
frames per backend in each of the two workloads, after 48-frame
warmup per case, using actual texture update/draw calls. All attempted
timed submissions succeeded. Milliseconds between starts; medians of
three per-run percentiles, maximum across all runs:

### Mixed offscreen draw workload

| Mode | WGPU p50 | Native p50 | WGPU p95 | Native p95 | WGPU p99 | Native p99 | WGPU max | Native max |
|---|---:|---:|---:|---:|---:|---:|---:|---:|
| Mailbox | 0.685 | 0.415 | 0.834 | 0.517 | 1.024 | 0.651 | 2.000 | 1.659 |
| Mailbox + pressure | 0.688 | 0.437 | 0.804 | 0.549 | 0.913 | 0.689 | 1.972 | 1.788 |
| Immediate | 0.653 | 0.411 | 0.795 | 0.518 | 0.906 | 0.608 | 1.985 | 1.506 |
| FIFO | 4.165 | 4.168 | 4.294 | 4.299 | 4.380 | 4.429 | 4.755 | 7.414 |

### Mixed offscreen + streamed video

| Mode | WGPU p50 | Native p50 | WGPU p95 | Native p95 | WGPU p99 | Native p99 | WGPU max | Native max |
|---|---:|---:|---:|---:|---:|---:|---:|---:|
| Mailbox | 0.742 | 0.451 | 0.875 | 0.551 | 1.030 | 0.637 | 2.788 | 1.743 |
| Mailbox + pressure | 0.748 | 0.462 | 0.886 | 0.565 | 0.991 | 0.646 | 2.384 | 4.566 |
| Immediate | 0.725 | 0.459 | 0.877 | 0.563 | 0.997 | 0.724 | 2.359 | 1.706 |
| FIFO | 4.165 | 4.166 | 4.291 | 4.313 | 4.363 | 4.441 | 7.243 | 5.251 |

Output digests remain `6a2bf4874cc45977` and `bbd57049db5f743e`.
Uncapped medians and p99 improve across the board; FIFO tail and
occasional maximum intervals still do not establish stutter parity.
The default renderer must remain unchanged.

## Actual gameplay render trace

The shell's existing StepMania 3.95 gameplay composition fixture now
optionally writes raw captures and replays 64 changing compositions
from the scripted-versus stage. This renders the real gameplay UI,
resident noteskin sprites, player feedback and song Lua foreground
through the public renderer API, rather than only synthetic quads.
The default (non-pacing) fixture is unchanged.

```powershell
cargo test --locked --release -p deadsync-shell --features native-wgpu-vulkan-preview --lib --no-run
python tools/wgpu-vulkan-reference/compare-gameplay.py <printed-test.exe> --frames 16384
```

All five hidden-window gameplay screenshots (P1, P2, reverse P1,
versus, scripted versus) matched byte for byte. In each pacing case,
all five visible-window screenshots and the last pacing capture also
matched. Each backend submitted 16,384 measured frames per mode after
128 warmup frames, drawing 7,512,064 vertices per mode; the pacing
capture digest was `00ebfa7ad1c569de` throughout. Release timings
on the same Windows GPU, one run per backend/mode, in milliseconds:

| Mode | Backend | p50 | p95 | p99 | p99.9 | Max | >4.167 ms | >8.334 ms |
|---|---|---:|---:|---:|---:|---:|---:|---:|
| Mailbox | WGPU | 0.585 | 0.700 | 0.818 | 1.862 | 16.174 | 3 | 1 |
| Mailbox | Native | 0.370 | 0.492 | 0.584 | 1.526 | 1.908 | 0 | 0 |
| FIFO | WGPU | 4.167 | 4.329 | 4.453 | 4.988 | 42.526 | 8157 | 3 |
| FIFO | Native | 4.165 | 4.343 | 4.484 | 5.090 | 6.414 | 8032 | 0 |

The trace isolates rendering and presentation of precomposed gameplay
snapshots, not live gameplay simulation, audio synchronization or
physical scanout. Mailbox improves both typical and tail intervals;
FIFO maintains the refresh-limited cadence and had fewer large
intervals in this sample, but p99/p99.9 remain slightly higher. The
large WGPU outliers in this individual run cannot establish an
intrinsic difference in long-session stutter frequency. Before
replacing WGPU, repeat sustained live gameplay on other GPUs/drivers,
including the systems with reported stuttering.

Both application feature configurations pass `cargo check --locked
--offline --bin deadsync` (with and without the preview feature), and
the new native architecture guard passes. The full architecture suite
reports 248 passed and three unrelated pre-existing assertions
(`build_asset_copy_has_no_external_dependency`,
`noteskin_model_cache_and_actors_use_canonical_notefield_owner`, and
`simply_love_notefield_uses_canonical_composition_boundaries`); this
pass changes none of the relevant failing code or dependency entries.

See [pass 7](native-live.md) for the subsequent shipping-path live
autoplay measurements and unbounded per-frame trace.
