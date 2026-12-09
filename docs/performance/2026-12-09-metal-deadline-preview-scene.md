# Metal deadline preview — full ordered scene pass

## Objective / reference

Second independent pass: expand the compact sprite prototype to consume the
application-style ordered scene records without linking the existing renderer,
window, math, image, collection, or Objective-C wrapper crates. Primary metric
is CPU draw with updates and accepted-frame interval tails at 240 Hz on the
older Intel test machine; secondary is 120 Hz and steady-state allocations.
No reduced image quality or reordered operations. Existing native Metal
remains the production path.

Same exact native reference revision as the first pass:
`eb071863209e04b8c0e4a273d7b42c57edfaca88`. Actual native renderer built before
the scene implementation, same source snapshot and release profile.
Preserved scene baseline executable SHA-256:
`2c9e204d65c58aa05920e29ac4f099e536338c53160d378572f827e8bf6a9a72`.
Adaptive-policy sweep executable:
`3379b5dc156015715872da094dc7739bab67595ae3d00938c130b7f6704fe7ed`.

MacBookAir6,1, i5-4260U, Intel HD Graphics 5000, macOS 11.7.11, 4 GiB RAM,
x86-64, Rust 1.100.0; same staged absolute Mach cadence for both paths, same
visible 960x540 window, 120 warmup submissions at tested rate; separate
96x96 actual drawable readbacks. Release opt-level 3, full LTO, panic abort,
no debug assertions/overflow checks, identical inputs. No competing build
during timed runs. The same frame data is shared through the optional
comparison bridge; its conversion cost is included in preview draw time.

## Change

- Direct, full native Metal shader suite (shared compact sprite source plus
  YUV420, mesh, model/reflection/additive, depth-clear stages). Four draw
  families, five blends, color-only vs color/alpha write masks, six native
  independent depth states and all eight sampler choices precompiled.
- Multi-image generation-checked arena, mipmap generation, native sampler
  override rules, planar video parameters. Private textures, tight aligned
  staging rows and one reusable bounded staging buffer per upload slot.
  Updates for RGBA and YUV are encoded in the frame's own command buffer,
  not a separately submitted upload command. No new Rust or GPU staging
  object per update; same queue orders writes and prior reads.
- Preallocated four shared vertex/instance streams. Retained geometry uses
  bounded renderer-owned dense slots; admission is cold with transient
  fallback in the A/B consumer. No eviction/pruning on the draw path.
- Ordered AFT graph: same native target allocation and alpha contracts,
  preservation and target sampling, including depth inside each pass.
  Changed ordered sets are allocated transactionally without draining
  previous GPU work; submitted command buffers retain old resources.
  Unchanged sets require no allocations. Targets may be explicitly prewarmed.
- Exact packed layout checks in the tools, cached per-encoder vertex offsets,
  projections, textures, samplers, blend/cull/depth states. One command buffer
  per frame with one encoder per required pass; no per-draw Rust allocations.
- Validate bounds, generations, image shape, update byte capacity and target
  self-feedback before mutation. Busy/suspended/drawable-unavailable frames
  leave image and target content unchanged. Old-size window drawables are
  deferred rather than paired with the wrong depth extent; recording failures
  poison the stream.

Native Metal currently uses BGRA8 and the full backing extent for *all* AFTs
and clears depth each pass, ignoring the producer float-color/viewport/depth
flags. Preserve that behavior here rather than make an unrelated visual
change. AFT set changes replace the set just as native does; stale/inactive
target references are skipped. One intentional definition of previously
unspecified behavior: a new target sampled before its first producer pass
is explicitly cleared to its normal initial color/alpha, rather than reading
private texture allocation contents. Only such cold forward targets need
the extra clear; typical graphs do not.

## Correctness

Fixtures from tests/support/vulkan_scene.rs and draw_batching.rs exercise the
actual native backend and preview. Native capture vs preview:

| Fixture | Frames | Result |
| --- | ---: | --- |
| Mixed sprite/video/colored mesh, alternating 640x360 YUV and RGBA updates | 168 | all bytes exact |
| Full material/depth/retained/transient, sphere maps, cull, two textures | 168 | all bytes exact |
| AFT graph/alpha/float flags/preserve/resize/missing targets | 540 | 539 exact; one undefined-forward case below |
| Minified 128x128 mipmapped RGBA, nearest/linear override, repeat | 24 | all bytes exact |

Total 900 captures (8,294,400 pixels), 899 exact against unmodified native.
AFT frame 0538 reads a newly allocated target before any producer pass;
unmodified native has 12,711 differing channels (max delta 94), while the
preview deterministically clears that target. All other AFT frames, including
subsequent normal graph execution, match. The indexed and non-indexed
variants were checked against the native baseline. Exact output was retained
when selecting mode based on graph presence.

To isolate the discrepancy, a separate diagnostic native executable was
built from the preserved source with one temporary change: clear fresh
AFTs before the first producer pass. The original reference binary was
preserved and the scratch native source restored afterward. That reference
matched **all 540 AFT captures, 4,976,640 pixels, zero channel differences**
against the adaptive preview, including 0538. This confirms the discrepancy
is the old undefined initial allocation read, not a different shader,
blend, target ordering, or texture sampling equation. No production native
source has changed.
Real offscreen GPU lifecycle test passed resource generations and deletion
while GPU work retains backing storage, invalid/suspended updates leaving
pixels unchanged, resize, retained cache saturation, self-feedback rejection,
defined forward sampling on first frame, and previous committed contents on
the next. Nine portable tests pass; x64/arm64 macOS compile and strict
Clippy checks and repository dependency isolation guard pass. None of these
checks measure physical scanout or Apple Silicon runtime.

## Workloads and geometry selection

Mixed workload: 1,025 sprites, 73 ordered operations, no targets, 75% frames
update the 640x360 YUV planes plus RGBA. Full workload: 1,026 main sprites,
82 main ops, four textured instances, three targets (320x180, 512x288,
640x360), 98 additional offscreen operations. Cached as well as transient
geometry, all depth/blend/material logic. Includes bridge conversions,
staging, encoding, acquisition, submission and GPU slot wait; accepted
interval includes cadence and app loop. No Rust allocations/reallocations
in measured warm calls, for either renderer.

Initial geometry sweep at 240 Hz (microbenchmarks 1,200–2,400 measured
requests per variant, candidate V2 with extent/forward fixes):

| Workload | Policy | p50 draw (ms) | p99 draw (ms) | Max draw (ms) |
| --- | --- | ---: | ---: | ---: |
| Mixed | Native | 0.7860 | 1.1477 | 2.0619 |
| Mixed | Two slot, indexed | 0.4464 | 0.5917 | 1.7985 |
| Mixed | Two slot, non-indexed | 0.4374 | 0.5352 | 0.8115 |
| Full | Native | 1.5537 | 1.8611 | 2.2997 |
| Full | Two slot, indexed | 1.1212 | 1.3816 | 1.8500 |

Earlier 1,800-request full non-indexed run had p50 1.2145, p99 2.3933 ms.
Three slots in the earlier 1,200-request full case: 1.1179/1.6023 ms,
but p99.9 2.9197 ms vs indexed two-slot 1.6655 ms. The initial two-slot choice prioritized lower in-flight depth. Both variants are available for different drivers;
adaptive geometry precompiles both and selects non-indexed for ordinary
frames, indexed for offscreen-composed frames. All reported timings use
actual visible submission, not displayed refresh rate; one indexed mixed
run deferred one request, rather than silently counting it as submitted.

## Final adaptive policy, pacing and capacity

The actual 2-slot adaptive candidate, with the same 1.8 ms slot-reuse
deadline, was tested again. Initial fixed-indexed full graph runs were good,
but one adaptive full run deferred 33 of 2,400, with p99 draw 2.5098 ms.
On the heavier workload the CPU is not the sole limiting resource; the GPU
and display/command completion must also catch up. A longer three-slot sweep
tested that isolation instead of hiding deferral as a rendered frame.

| Full graph 240 Hz, 3,600 requests, 1.8 ms budget | p50 | p99 | Max | Submitted / requested | Missed cadence ticks |
| --- | ---: | ---: | ---: | ---: | ---: |
| Preview 3 slots first run | 1.1156 | 1.4875 | 3.6771 | 3600/3600 | 1 |
| Native 3 slots | 1.4886 | 4.1016 | 5.9698 | 3600/3600 | 55 |
| Preview 3 slots repeat | 1.2717 | 2.8284 | 5.9399 | 3428/3600 | 3 |

The same machine's native and candidate graph timings varied materially in
back-to-back sustained runs. Thermals/power or WSI/GPU scheduling may
contribute, but no controlled power-frequency investigation was performed.
The preview's short deadline rejected 172 requests in the second run; that
is not a successful result. Three slots improve ordinary overlap, but do
not alone eliminate overload.

As an experiment, the caller reserved 2.8 ms of the 4.17 ms period for slot
reuse, rather than an unnecessarily short 1.8 ms. The same adaptive geometry
and three slots, with no shader quality changes, were measured again:

| Workload | Mode | p50 draw (ms) | p99 draw (ms) | Max (ms) | Accepted | Missed |
| --- | --- | ---: | ---: | ---: | ---: | ---: |
| Mixed 240 Hz, 2400 | Native | 0.8618 | 0.9784 | 1.1589 | 2400 | 0 |
| Mixed 240 Hz, 2400 | Preview 3 slots | 0.4441 | 0.5080 | 0.9238 | 2400 | 0 |
| Full 240 Hz, 1800 | Preview 3 slots, 2.8ms, adaptive wait | 1.0937 | 1.4505 | 2.0468 | 1800 | 0 |
| Full 240 Hz, 1800 | Preview 3 slots, 2.8ms, spin | 1.1797 | 1.6393 | 3.3476 | 1800 | 0 |
| Full 180 Hz, 1800 | Native | 1.2060 | 1.4881 | 2.4195 | 1800 | 0 |
| Full 180 Hz, 1800 | Preview 3 slots | 0.7485 | 0.9853 | 3.3798 | 1800 | 0 |

Mixed median is ~48% lower, p99 ~48% lower in the shown comparison.
Full graph 180 Hz median ~38% lower, p99 ~34% lower; preview maximum is
higher. Comparison with the earlier unthrottled 240 Hz native graph
run (1.6344/1.9017 ms) is favorable for the 2.8ms-budget variant, but
long-run graph behavior is not uniformly improved. Pure spinning did not
earn the default. Adopt three scene slots as the initial configuration,
keep two for compact sprites and allow explicit slot/geometry policy.
A caller that sees GPU pressure should use a measured sustainable cadence
rather than maintain an overloaded cap. Slot reuse remains caller-deadline
driven; nothing changes the song clock.

The final default (three slots, Auto geometry, adaptive wait) was rebuilt
after restoring the unmodified native source. With 2.8ms slot-reuse budget,
2,400 full-graph requests at 240 Hz all submitted, 239.77 submissions/s,
one missed cadence tick, zero over-period draw calls; p50 1.0684 ms,
p99 1.5808 ms, max 2.2139 ms; accepted interval p99 4.5437 ms, max 8.1785 ms.
The rare host miss still matters. Final executable SHA-256:
`84af004c404f370cb2c064bfe80529ffba4cf147c53827e04480d3509828a56a`.
The final three-slot default passed all 900 captures against the defined reference (zero differing channels). The previous compact path's 30 reference frames also stayed byte-exact
after sharing pipeline creation helpers.
**Decision:** keep the full scene renderer as an isolated preview. Significant
CPU and typical-tail gains with exact defined rendering behavior, no Rust
allocations and full asset/target API support. The test machine can deliver
the application-shaped graph at 240 Hz in the measured 2.8 ms-budget samples,
but the longer strict-deadline runs demonstrate the remaining tail risk.
A 180 Hz graph cadence also accepted every request in its measured runs.
The preview is not yet the production Metal backend; full live facade parity,
hardware diversity and presentation isolation remain gates.

Reproduction: tools/compare_native.py scene baseline / scene, then
scene-baseline and scene-candidate from target/metal-preview-ab, as in README.
Use DEADLIB_METAL_SCENE_SLOTS=2 to reproduce the two-slot cases,
DEADLIB_METAL_SCENE_BUDGET_US=2800 for the adaptive-slot trial, and
DEADLIB_METAL_SCENE_SPIN=1 to select spin explicitly. Logs in ignored
target/metal-preview-ab and the dedicated Mac scratch directory.