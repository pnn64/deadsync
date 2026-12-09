# OpenGL deadline preview: textured models and ActorFrameTexture graph

## Scope and baseline

Fourth independent preview pass. Preserve the compact renderer and the
previous mixed sprite/mesh/video path, add the remaining main rendering
features required by Lua scenes, and compare exact output and frame timing
with the existing native OpenGL backend. No production renderer or game-clock
change, and no new dependencies.

Preserved executable: `target/gl-preview-full-ab/baseline.exe`, SHA-256
`29743E821CFA65D170F6A4DC8A037BFAADEF7CCFC92DC59EE426575AFE484180`
(native GL code at `c2936e109`, new scratch test host). The previous preview
is saved in the same directory as `previous-preview.exe`. The comparison
uses Windows x64, Rust 1.100.0, release/full LTO, GTX 1650 SUPER, NVIDIA
610.88, 960x540 immediate swap and nominal 240 Hz display; the crate remains
unlinked from the game. The working tree already contained an unrelated asset
cache change, not part of this work.

## Design

- `SceneRenderer` adds native-layout 60-byte textured vertices and 184-byte
  instanced records. Checked-in native shader logic preserves sphere texture
  generation, winding, two material stages, UV shift, tint and mask. A single
  primary/additive binding cache tracks state without reordering commands.
  Mesh sampler override and default-repeat semantics match native GL. The
  per-version sampler cache also preserves the logical sampler state when a
  dynamic texture advances to a different physical copy.
- Retained geometry is registered as immutable GL storage with bounded
  admission (default 16 MiB). The caller keeps the returned local ID;
  transient geometry remains in a preallocated slot. Engine layout and all
  field offsets are compile-time-checked in the optional scratch bridge.
- Per-frame streams for sprites, colored vertices, textured vertices and
  instances are uploaded once per class; pass ranges select their own
  disjoint data. No repeated orphaning of the same geometry within a frame.
  The base-instance extension is optional, with a VAO-offset fallback.
  The full scratch bridge flattens multi-pass engine streams into reserved
  host arrays, preserving the direct borrowed main-only path. Throughput
  includes this preparation; draw durations exclude it.
- RGBA8 and RGBA16F render targets, optional DEPTH_COMPONENT16, alpha or
  RGB-style opaque targets, padded viewport, Y-flipped cameras and winding,
  all independent depth test/write/fail combinations and isolated depth
  clears. Execute target passes in supplied order, then the window pass.
  Same-context command ordering provides synchronization. Preserve follows
  native positional resource slots, including inactive targets, resize,
  format/depth changes and first-use clear.
- FBOs are allocated only on changed descriptors, and `prepare_targets`
  allows moving this activity to loading boundaries. New forward-referenced
  attachments start with defined zero color. Direct sampling of the same
  attached image is rejected before any draw/update (undefined native GL
  feedback); ordered cross-target feedback and previous-frame preservation
  remain supported. Missing target references follow native skip/fallback
  semantics. No unconditional `glFinish` in normal presentation.
- Follow-up optimizations skip depth-buffer clears in the window pass when
  depth is unused, avoid duplicate depth-test state changes, and retain
  the independent compact path. Validates every stream range before touching
  a frame's GPU resources; suspended or busy frames do not update targets.

## Exact GPU behavior

The 168 new main-pass captures use the existing native 60-case matrix plus
24 additional sphere-map/additive/culling/UV-shift/dual-geometry cases, two
video phases each. All 540 AFT captures cover combinations of float/byte
color, depth/alpha, independent depth modes, nearest overrides, preserved
color/depth, explicit clear, resized and inactive targets, and ordered
chains including forward references. The previous 168 main-pass captures
are also retained as regression fixtures.

All **876 complete RGBA files** (96x96, 36,864 bytes each) match for each
of the final three variants: GL 4.6 compatibility + persistent Single,
actual GL 3.3 core + SubData + forced VAO base offsets, and GL 4.6 persistent
Ring. No image tolerance. 2,628 validated captures across the three variants.
Actual context checks include generation rejection, idle, rejected updates,
suspended resize, restored pixels, AFT prewarm, rejection of same-attachment
sampling and preserved color after a rejected/deferred frame. Native output
was not modified to obtain parity.

## Performance workload

Visible 960x540 main pass, 1,026 sprites, 82 main operations (including
textured meshes) plus three target passes with 98 operations at 320x180,
512x288 and 640x360. Includes retained and transient textured geometry,
float/depth attachments, and 640x360 video plus 4x4 RGBA updates on 75% of
frames; 120 warmup frames. Draw-with-updates times include CPU submission,
texture uploads, waits and swap, not the host bridge preparation. Accepted
interval and requests/s include bridge and event loop. `pressure` on native
enables its existing full-context finish after swap; preview always uses
bounded slots, independent of this flag. 4,800 measured frames each.

Initial A/B and upload alternatives:

| Backend | 240 Hz p50 ms | p99 ms | max ms | missed ticks | over budget | uncapped req/s | uncapped p99 ms |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| Native pressure | 1.8050 | 2.9436 | 9.2763 | 32 | 7 | 612.08 | 2.3308 |
| Native no-pressure | 0.1514 | 0.8671 | 4.4925 | 3 | 3 | 671.62 | 2.2421 |
| Preview persistent | 0.1679 | 0.3887 | 1.4262 | 4 | 0 | 716.61 | 2.1308 |
| Preview SubData | 0.2008 | 0.7964 | 4.8482 | 1 | 1 | 667.45 | 2.3752 |

Persistent remains preferred when supported: initial throughput ~6.7% above
native no-pressure and ~17% above pressure, p99 draw substantially better
at 240 Hz, though host cadence still missed four ticks. SubData remains
necessary as the older-driver fallback; not a default speed improvement.

Repeat 4,800-frame A/B after the depth-clear/state optimization (retained):

| Backend | 240 Hz draw p50 ms | draw p99 ms | draw max ms | accepted interval p99 ms | Missed ticks | Uncapped req/s | Uncapped draw p99 ms |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| Native no-pressure | 0.1615 | 0.8957 | 2.6351 | 5.6321 | 0 | 703.19 | 2.2101 |
| Preview persistent | 0.1801 | 0.5032 | 2.1265 | 4.5129 | 0 | 753.60 | 2.0358 |

Both accepted every frame. The retained preview raised uncapped throughput
by 7.2% against no-pressure on the repeat, cut capped P99 draw latency by
43.8%, and cut capped P99 accepted interval by 19.9%. Median capped CPU
submission is still 0.019 ms higher. Uncapped maximum draw latency was
2.7078 ms vs 5.3342 ms in the repeat native run. The prior pressure baseline
was 612.08 requests/s with a 2.9436 ms capped P99. All timed render calls,
including the preview bridge conversion, measured zero Rust allocations or
reallocations (driver internals are not measured).

Simple-scene regression check (previous 1,025-sprite, 73-op workload):
4,800-frame throughput runs varied with driver/host conditions, including
899.75 vs 926.40 requests/s for retained candidate vs prior preview. A
subsequent 2,400-frame sweep compared the previous preview (1,163.54/s,
1.4642 ms uncapped p99) with the retained unified recorder (1,183.05/s,
1.4298 ms uncapped p99). Capped p99 draw was 0.4813 vs 0.4508 ms, and
accepted-interval p99 4.5837 vs 6.0003 ms, zero vs one missed tick.
There is no evidence to claim universal speedup in simple scenes. An
additional compile-time sprite/mesh-only recording specialization was
**rejected**: 1,150.55/s uncapped, 1.1855 ms capped draw p99, three misses;
it did not reliably improve the real workload. Keep the unified recorder
with the cheaper no-depth path and the independent compact atlas renderer.

The raw timings and reference binaries/captures are in
`target/gl-preview-full-ab/`. See the README for reproducible commands.
Trial-to-trial variability remains; no claim that swap acceptance proves
physical scanout or that this backend guarantees no stutters.

## Gate before production replacement

The independent preview now has textured-model and AFT parity coverage
on this Windows hardware, including the real GL 3.3 fallback. The next
step is an opt-in bridge to the game resource/scene APIs, then actual
Lua-song gameplay, chart traces, resource changes, long sessions, and
old GPUs/multiple refresh rates. Keep production OpenGL and its GL 2.1/ES
compatibility paths untouched until the complete end-to-end evidence
justifies replacing them. Native Linux/macOS context construction and
same-attachment feedback semantics remain deliberate limits.
