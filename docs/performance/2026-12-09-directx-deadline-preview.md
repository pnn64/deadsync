# DirectX deadline preview: first native D3D11 pass

## Contract, hardware and baseline

This is a new standalone preview, not a replacement of the existing
application backend. At HEAD `9b391015b` Deadsync does not have a native
DirectX renderer: `DirectX`, `DX12`, and the retired wgpu aliases resolve
to native OpenGL. The baseline therefore uses the unchanged native OpenGL
path and the independent OpenGL Preview, not an invented prior D3D11
implementation. The directx-preview crate enters the workspace only;
the facade, menu choices, native renderers, clock and audio are unchanged.

Followed `rust-maximum-performance.md`: measure actual GPU rendering and
presentation with identical frame records, pixel output, dimensions,
clock, visible window, optimized profile, and warmup. Optimize tail draw
latency and accepted intervals at sustainable caps first, then accepted
uncapped throughput. Do not trade output fidelity or old-device
compatibility for performance. Do not count failed submissions as FPS.
The narrow first-pass contract is 48-byte compact, axis-aligned, nearest
clamped RGBA sprites in painter order over opaque black, matching the
original GL preview workload. It does not yet cover the full game
renderer graph.

Host: Intel Xeon E5-2696 v4 (22 physical / 44 logical cores), GTX 1650
SUPER, NVIDIA 610.88 (32.0.16.1088), Windows 11 Pro 10.0.26100,
1920x1080 desktop reporting 239 Hz, Rust 1.100.0 x86_64-pc-windows-msvc
LLVM 23.1.5. The A/B host uses a 960x540 visible window, fixed synthetic
scrolling-note atlas, one instance batch, same absolute rational
scheduler with reusable high-resolution timer and 500 us spin margin.
Each measured attempt samples elapsed time, independent of prior
successes. The native GL reference receives the same full producer
records; its narrow-to-full fixture conversion is outside draw timing.
240 warmup attempts, opt-level=3, fat LTO, no debug assertions, no
GPU timestamp instrumentation in the steady-state A/B. Both old GL
paths are unchanged. No competing benchmark/compile started by this
task during timing.

## Native design and alternative policies

- D3D11CreateDevice + a small typed SDK ABI. Feature levels 11.1 through
  10.0; retry without 11.1 on old runtimes. Explicit WARP diagnostic
  option, no silent software path. Single-thread-owned immediate context.
  Checked-in Shader Model 4 DXBC from SDK fxc (no runtime compiler).
- Discover adapter and DXGI factory from the device. Prefer flip discard
  on Windows 10+, flip sequential when supported, legacy discard on older
  runtimes. Request tearing only after the Factory5 feature check. Optional
  waitable object and explicit maximum frame latency; no unconditional
  assumption that a newer interface is available.
- Indexed instance draw with immutable atlas, static sampler/blend/raster/
  shaders and per-slot fixed capacity stream allocations. Each frame
  restores only the RTV binding required after flip-model present and the
  active stream. Compare four-vertex triangle strip and three upload modes.
- Bound slot reuse separately from DXGI queue admission. A no-flush
  D3D11 event query follows each command stream; never overwrite a slot
  before that query retires. Flip-model Present is nonblocking when
  supported; queue/present busy and occlusion return explicit deferrals.
  A failed present after recording still protects the GPU work with its
  retirement query. Rare failed presents explicitly flush so queries
  progress. Optional early/late preflight waits before sampling a scene.
- No per-frame Rust allocation, no full idle wait, no shader compilation,
  no readback in measured draws. Resize and destruction release references
  and unbind native targets, and capture copies rows with correct pitch.
  Offscreen has an explicit target rather than counting hidden-window
  requests as scanout.
- Frame cadence is separate from command and presentation progress.
  A reusable high-resolution waitable timer does not globally alter timer
  resolution. Explicit deadline waits do not guarantee driver calls or
  OS scheduling are bounded.

See Microsoft [DXGI flip guidance](https://learn.microsoft.com/en-us/windows/win32/direct3ddxgi/for-best-performance--use-dxgi-flip-model),
[swap effects](https://learn.microsoft.com/windows/win32/api/dxgi/ne-dxgi-dxgi_swap_effect),
[Present flags](https://learn.microsoft.com/en-us/windows/win32/direct3ddxgi/dxgi-present)
and [Map flags](https://learn.microsoft.com/en-us/windows/win32/api/d3d11/ne-d3d11-d3d11_map_flag).
The event query is a GPU retirement signal and the waitable object is
admission, not a physical presentation timestamp.

### Upload/geometry/presentation sweep

First query-only A/B host SHA-256
`dbb8e92cdb404db1ff024427b5cdb15d48e029f627377e6bada5e971eec6a0e1`.
1,800 measured 480 Hz attempts per variant, 1,000 sprites, 2 slots,
VSync off, unless listed otherwise. All attempts accepted with zero Rust
allocations/reallocations.

| Policy | Draw p50 us | Draw p99 us | Accepted interval p99 us | Missed cadence ticks |
| --- | ---: | ---: | ---: | ---: |
| Indexed, discard, waitable flip, latency 1 | 85–87 | 152–171 | 2344–2387 | 0 / 0 |
| Strip, discard | 85 | 180 | 2552 | 5 |
| Indexed, no-overwrite | 86 | 154 | 2505 | 1 |
| Indexed, UpdateSubresource | 89 | 145 | 2349 | 0 |
| No waitable object | 174 | 300 | 2402 | 0 |
| Three buffers, latency 2 | 89 | 165 | 2364 | 0 |
| Blocking Present | 86 | 163 | 2476 | 1 |
| Legacy blit | 200 | 491 | 2523 | 2 |

Keep indexed discard, waitable flip and latency 1. No-overwrite and
UpdateSubresource are valid explicit comparisons but do not show a
repeatable overall win over discard here. Retain a configurable
three-buffer/latency-two path for later workload-specific testing,
not an unconditional extra frame of latency.

### Rejected default: modern timeline fence

The D3D11.4 native fence path was added as an explicit diagnostic and
measured against the original event query. The device supports both.
Second A/B host SHA-256
`5083a23d59ca36525e94b26cf9f48444324750ebf7923ce8cc3d39324aee5d3a`.
Each 480 Hz case ran 1,800 frames, interleaved query, fence, fence,
query, all accepted.

| Synchronization | Draw p50 us | Draw p99 us | Slot-wait p50 us |
| --- | ---: | ---: | ---: |
| Event query | 86–88 | 161–166 | 11.0–11.1 |
| Native timeline fence | 315–321 | 454–480 | 0.4 |

Signal itself increased record/driver time substantially despite
cheaper polling. Uncapped, the original two-buffer/latency-one query
run accepted 2,957.62 submissions/s, vs 2,106.62/s on the timeline fence
with two queue deferrals. Removing the waitable object with the native
fence accepted 2,829.34/s but rejected 96 presents. Three buffers and
three slots, latency two with the native fence recovered 2,969.20/s,
but did not establish a low-latency capped win. **Reject timeline fence
as the default.** It remains a capability-checked opt-in experiment for
other drivers, not an assumed optimization. The original event-query
path works on the original D3D11 feature-level-10.0 runtime contract.

## Final default A/B

Same optimized binary SHA-256
`157b310a82ba1d8ed3df938b80e01d5fa902b69a48fd54b677ec9628a4256333`.
Default is event query, indexed, discard upload, two slots and buffers,
flip discard, tearing enabled, waitable latency one. Each narrow capped
and uncapped case is repeated in native, DX, GL Preview, GL Preview, DX,
native order; the table shows the run ranges. All three backends used
VSync off. GPU/presentation times are not physical display scanout.

| Workload | Backend | Draw p50 ms | Draw p99 ms | Max draw ms | Accepted interval p99 ms |
| --- | --- | ---: | ---: | ---: | ---: |
| 1k sprites, 240 Hz (2400/run) | Native GL | 0.065–0.067 | 0.272–0.336 | 1.408–6.241 | 4.504–4.857 |
| | GL Preview | 0.065–0.066 | 0.599–0.700 | 3.444–4.070 | 4.701–4.706 |
| | DirectX Preview | 0.088 | 0.152–0.156 | 0.338–0.734 | 4.332–4.379 |
| 1k sprites, 480 Hz (3600/run) | Native GL | 0.065–0.066 | 0.259–0.288 | 1.352–3.851 | 2.507–2.832 |
| | GL Preview | 0.067–0.075 | 0.325–1.248 | 1.498–7.182 | 2.519–3.218 |
| | DirectX Preview | 0.087 | 0.152–0.161 | 0.308–0.348 | 2.484–2.899 |
| 10k sprites, 240 Hz (2400, one run) | Native GL | 0.139 | 0.348 | 1.398 | 4.506 |
| | GL Preview | 0.108 | 0.332 | 1.568 | 4.525 |
| | DirectX Preview | 0.132 | 0.217 | 0.641 | 4.389 |

All capped frames accepted. Cadence misses differ from deferred frames:
measured at 240 Hz, native 1/2, GL Preview 1/0, DX 0/1; at 480 Hz,
native 10/2, GL Preview 0/24, DX 2/8. DX capped median has ~22 us extra
cost vs native GL in the narrow scene, but substantially better draw
tails; no universal improvement in wake/scheduler tails. Dense render
case all three miss zero. DX accepted interval maximum at 240 Hz
was still 8.25 ms (draw max 0.734 ms); the scheduler can miss even
when draw cost is small. This is not a zero-stutter guarantee.

| Uncapped, 1k sprites (12,000/run) | Native GL | GL Preview | DirectX Preview |
| --- | ---: | ---: | ---: |
| Accepted/s | 1495.84–1620.09 | 1407.47–1591.53 | 2925.09–2930.76 |
| Draw p50 ms | 0.558–0.607 | 0.580–0.654 | 0.297–0.300 |
| Draw p99 ms | 0.914–1.015 | 1.025–1.257 | 0.530–0.564 |
| Max draw ms | 4.533–6.965 | 5.143–7.415 | 2.091–3.022 |
| Accepted interval p99 ms | 0.955–1.059 | 1.052–1.281 | 0.562–0.606 |

All 12,000 attempts accepted in every run; same requested scene size,
different elapsed durations, actual accepted requests/s above. DirectX
is 1.81–1.96x the observed native GL uncapped submission throughput.
No claim of 2,900 Hz physical refresh. Zero Rust heap allocation and
reallocation in every measured renderer call in the sweep and final A/B.
Driver allocations are not included in that counter.

Forced FL10.0 and legacy blit on this same modern physical GPU accepted
1800/1800 at 240 Hz, p50/p99 0.189/0.388 ms, 1 missed cadence tick.
The modern path adjacent repeat was 0.090/0.155 ms, 2 missed ticks.
Older hardware/Windows 7 is not physically benchmarked in this pass;
forced feature level and legacy swap effect validate the fallback
contract on Windows 11, not actual old-driver performance or OS support.

## Correctness and scope

The 960x540 fixed-time 1,000-sprite capture is byte-identical to the
native GL and GL Preview captures, including all 518,400 pixels, for
indexed and strip, all three upload modes, forced FL10.0, flip sequential,
and legacy blit. Real offscreen GPU lifecycle checks at forced FL10.0
cover both geometries and all three uploads, UV orientation, straight
alpha painter order, zero clear, variable counts, invalid capacity,
slot rotation, timestamp query retirement, suspension and resize.
Native timeline fence and event-query readbacks also match exactly when
the modern interface is available. The visible capture smoke verifies
release/recreation on the very same HWND.

Six portable unit tests, two real GPU tests, strict Clippy for all
targets, x86/x64/arm64 Windows compilation, Linux portable compile,
and architecture isolation guard pass. The crate's complete Cargo tree
contains only itself. Scripts use SDK headers and precompiled DXBC;
there is no shader compiler in the Rust/runtime dependency graph.
No integration or default renderer change until the full sprite,
textured mesh, YUV/mipmapped images, ordered AFT graph and real gameplay
workload gates have been tested in a later pass.

Artifacts: `target/directx-preview-ab/sweep-480.log`,
`fence-and-queue.log`, `final-ab.log`, reference .rgba captures and
preserved query-only executable. The [crate README](../../crates/deadlib-render-backend-directx-preview/README.md)
contains reproducible build/benchmark commands.

### Additional final correctness and pressure checks

The final A/B executable also captured both the 1,000- and 10,000-sprite
workloads. Both matched native GL and GL Preview exactly (zero changed
RGBA byte channels, 518,400 pixels per image). This includes the dense
overlap case without relaxing cross-API blend rounding.

- Visible VSync, 120 Hz, timestamp diagnostic: 1200/1200 accepted,
  zero missed ticks, draw p50/p99 0.100/0.176 ms, GPU p50/p99
  0.141/0.246 ms. Final full-white capture matched exactly.
- Deliberate saturation, 10,000 sprites, uncapped with a **zero explicit
  wait budget**: 2933/6000 accepted, 3067 queue-busy deferrals,
  1488.94 submitted/s, draw p99/max 0.178/0.403 ms; no stale draw
  was counted as accepted. The next newly sampled full-white image
  captured exactly after recovery. This is an overload-safety probe,
  not a sustainable FPS recommendation.
- Forced FL10.0 legacy blit visible lifecycle with a 239.76 Hz
  rational cap: 200/200 accepted, zero missed ticks, exact capture
  before and after suspension, resize and same-HWND recreation.

DXGI frame-statistics sampling did not provide timing data for the
observed immediate cases. No physical scanout timestamps were
invented. A future pass should extend presentation telemetry before
making display timing claims.
